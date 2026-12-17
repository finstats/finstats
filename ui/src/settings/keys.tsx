// Settings → API and MCP: use FinStats from outside. The list of keys, what each opens and how it is doing; the MCP
// server, which takes the same keys; and, under `/settings/keys/new` and `/settings/keys/:id`, the steps that make a key
// or change one (key-steps.tsx). A key is shown once, when it is made or rolled, above the list. Administrators see
// everybody's.

import { type ReactNode, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { Avatar } from '@/components/media';
import { RelTime } from '@/components/time';
import { Status } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { CodeBlock, CodeLine } from '@/components/ui/code-block';
import { CopyButton } from '@/components/ui/copy';
import { PlainTable } from '@/components/ui/data-table';
import { DropdownMenu } from '@/components/ui/dropdown-menu';
import { EmptyState } from '@/components/ui/empty';
import { ErrorState } from '@/components/ui/error';
import { Icon } from '@/components/ui/icon';
import { SkeletonRows } from '@/components/ui/skeleton';
import { cn } from '@/finui/cn';
import { api } from '@/lib/api';
import { useData } from '@/lib/data';
import { dateTime, num, untilText } from '@/lib/format';
import { t, tNode } from '@/lib/i18n';
import { navigate, type PageProps } from '@/lib/router';
import { isAdmin, me } from '@/lib/state';
import { type SettingsSection, useArrival } from './common';
import { ask, openExport, saveAsTemplate } from './key-dialogs';
import { forgetDraft } from './key-draft';
import { FocusedHeading, KeySteps, LIST, NEW } from './key-steps';
import {
  type ApiKey,
  base,
  type Catalogue,
  feedUrl,
  type FreshKey,
  fromWhere,
  hasEnded,
  hasStarted,
  isCalendarAlone,
  mcpUrl,
  opensShort,
  type PermissionsAnswer,
  readCatalogue,
  troubles,
  whose,
} from './key-words';

// ---------------------------------------------------------------- what was just done

/** A key just made or rolled, with its secret, and what else was done: said once above the list, by whom. */
interface News {
  by: string;
  fresh?: { apiKey: FreshKey; rolled: boolean };
  done?: string;
}

// Handed from the step that did it to the list, in memory alone. Somebody who signs in after them on the same tab is
// shown nothing of it.
let handed: News | null = null;
const tell = (what: Omit<News, 'by'>) => {
  handed = { by: me().id, ...what };
};
function takeNews(): News | null {
  const mine = handed?.by === me().id ? handed : null;
  handed = null;
  return mine;
}

/** Asks, and revokes the key; `after` draws what is left. */
const revoke = (key: ApiKey, after: (done: string) => Promise<void> | void) =>
  ask({
    title: t('settings.keys.revoke_title', { name: key.name }),
    text: key.mine ? t('settings.keys.revoke_text') : t('settings.keys.revoke_text_theirs', { name: key.user_name }),
    yes: t('settings.keys.revoke'),
    doing: t('settings.keys.revoking'),
    danger: true,
    act: async () => {
      await api.del(`/keys/${key.id}`);
      await after(t('settings.keys.revoked', { name: key.name }));
    },
  });

// ---------------------------------------------------------------- the section

interface Keys {
  keys: ApiKey[];
  max: number;
}

function KeysSection({ params, query }: PageProps) {
  const view = useData<[Keys, PermissionsAnswer]>((signal) =>
    Promise.all([api.get('/keys', null, { signal }), api.get('/keys/permissions', null, { signal })]),
  );
  useArrival(view.data !== undefined);

  if (view.error) return <ErrorState error={view.error} onRetry={view.reload} />;
  if (!view.data) {
    return (
      <Card title={t('settings.keys.title')} sub={t('settings.keys.card_sub')}>
        {view.waiting && <SkeletonRows count={4} />}
      </Card>
    );
  }
  const [{ keys, max }, permissions] = view.data;
  const catalogue = readCatalogue(permissions);
  const mine = keys.filter((key) => key.mine && !hasEnded(key)).length;
  if (!params.task) return <KeyList catalogue={catalogue} keys={keys} mine={mine} max={max} reload={view.reload} />;
  return (
    <KeySteps
      id={params.task}
      query={query}
      catalogue={catalogue}
      keys={keys}
      full={mine >= max ? num(max) : null}
      onMade={(apiKey) => tell({ fresh: { apiKey, rolled: false } })}
      onChanged={({ name }) => tell({ done: t('settings.keys.saved', { name }) })}
      onRevoke={(key) =>
        revoke(key, (done) => {
          tell({ done });
          navigate(LIST, { replace: true });
        })
      }
      reload={view.reload}
    />
  );
}

// ---------------------------------------------------------------- the list

interface KeyListProps extends Keys {
  catalogue: Catalogue;
  /** How many of them are one's own and still work. */
  mine: number;
  reload: () => Promise<void>;
}

// A table, as Cloudflare lists its tokens: the name, what it opens, whose data and from where, and how it is doing, with
// what stands in its way said in full under its state.
const HEADERS = {
  name: t('settings.keys.name'),
  opens: t('settings.keys.col.permissions'),
  data: t('settings.keys.about.whose'),
  status: t('settings.keys.col.status'),
};
/** On a phone the table is a block for each key, and its column's name stands over each cell. */
const labelled = (label: string) => () => ({ 'data-label': label });
const headerProps = { scope: 'col' };

function KeyList({ catalogue, keys, mine, max, reload }: KeyListProps) {
  const [news, setNews] = useState(takeNews);
  const { fresh, done } = news ?? {};
  const make = useRef<HTMLAnchorElement>(null);
  const note = useRef<HTMLParagraphElement>(null);
  useLayoutEffect(forgetDraft, []);
  // What was pressed on a key is gone with the row it stood in: the focus goes to what came of it.
  useEffect(() => {
    if (done) note.current!.focus({ preventScroll: true });
  }, [done]);

  async function show(what: Omit<News, 'by'>) {
    await reload();
    setNews({ by: me().id, ...what });
  }
  const acts: KeyActions = {
    roll: (key) =>
      ask({
        title: t('settings.keys.roll_title', { name: key.name }),
        text: t('settings.keys.roll_text'),
        yes: t('settings.keys.roll'),
        doing: t('settings.keys.rolling'),
        act: async () => {
          const apiKey = await api.post(`/keys/${key.id}/roll`);
          await show({ fresh: { apiKey, rolled: true } });
          window.scrollTo(0, 0);
        },
      }),
    revoke: (key) => revoke(key, (said) => show({ done: said })),
    keep: (key) => saveAsTemplate(key, ({ name }) => void show({ done: t('settings.keys.template.saved', { name }) })),
  };
  function putAway() {
    setNews(null);
    make.current!.focus();
  }
  const count = { mine: num(mine), max: num(max) };

  return (
    <>
      {fresh && <FreshKeyCard key={fresh.apiKey.key} {...fresh} onDone={putAway} />}
      <Card
        id="keys"
        title={t('settings.keys.title')}
        sub={t('settings.keys.card_sub')}
        actions={
          <span id="key-new">
            <Button ref={make} variant="primary" size="sm" href={NEW}>
              <Icon name="plus" size={13} />
              {t('settings.keys.make')}
            </Button>
          </span>
        }
      >
        <p ref={note} className={cn('key-note', !done && 'sr-only')} role="status" tabIndex={-1}>
          {done && (
            <>
              <Icon name="check" size={14} />
              {done}
            </>
          )}
        </p>
        <PlainTable
          unstyled
          className="key-table"
          rows={keys}
          rowKey={(key) => key.id}
          rowProps={(key) => ({ className: cn('key-item', hasEnded(key) && 'is-ended'), 'data-key': key.id })}
          empty={<EmptyState title={t('settings.keys.none_yet')}>{t('settings.keys.none_why')}</EmptyState>}
          columns={[
            {
              key: 'name',
              header: HEADERS.name,
              headerProps,
              rowHeader: true,
              className: 'key-item__name',
              cell: (key) => <KeyName apiKey={key} />,
            },
            {
              key: 'opens',
              header: HEADERS.opens,
              headerProps,
              className: 'key-item__opens',
              cellProps: labelled(HEADERS.opens),
              cell: ({ permissions }) => opensShort(catalogue, permissions),
            },
            {
              key: 'data',
              header: HEADERS.data,
              headerProps,
              className: 'key-item__data',
              cellProps: labelled(HEADERS.data),
              cell: (key) => <KeyData apiKey={key} />,
            },
            {
              key: 'status',
              header: HEADERS.status,
              headerProps,
              className: 'key-item__status',
              cellProps: labelled(HEADERS.status),
              cell: (key) => <KeyStatus catalogue={catalogue} apiKey={key} />,
            },
            { key: 'menu', header: '', className: 'key-item__menu', cell: (key) => <KeyMenu apiKey={key} {...acts} /> },
          ]}
        />
        <p className="fui-field__help key-foot">
          {mine >= max ? t('settings.keys.foot_full', count) : t('settings.keys.foot', count)}
        </p>
      </Card>
      <McpCard catalogue={catalogue} />
    </>
  );
}

function KeyName({ apiKey }: { apiKey: ApiKey }) {
  const { id, name, mine, user_id, user_name, has_image, created_at, last_used_at, last_used_ip } = apiKey;
  return (
    <>
      <a href={`${LIST}/${id}`}>{name}</a>
      <span className="key-item__facts">
        {isAdmin() && (
          <span className="key-item__who">
            <Avatar id={user_id} name={user_name} size={18} hasImage={has_image} />
            {mine ? t('settings.keys.by_you') : user_name}
          </span>
        )}
        <span>{tNode('settings.keys.made_when', { when: <RelTime at={created_at} className="" /> })}</span>
        <span>{lastUsed(last_used_at, last_used_ip)}</span>
      </span>
    </>
  );
}

function lastUsed(at: number | null | undefined, ip: string | null | undefined): ReactNode {
  if (!at) return t('settings.keys.never_used');
  const when = <RelTime at={at} className="" />;
  return ip
    ? tNode('settings.keys.used_from', { when, ip: <span className="mono">{ip}</span> })
    : tNode('settings.keys.used_when', { when });
}

function KeyData({ apiKey }: { apiKey: ApiKey }) {
  const from = fromWhere(apiKey);
  return (
    <>
      <span>{whose(apiKey)}</span>
      {from && <span className="key-item__more">{from}</span>}
    </>
  );
}

function KeyStatus({ catalogue, apiKey }: { catalogue: Catalogue; apiKey: ApiKey }) {
  const wrong = troubles(catalogue, apiKey);
  const { expires_at } = apiKey;
  return (
    <>
      {wrong.map(({ tone, label }) => (
        <Status key={label} tone={tone}>
          {label}
        </Status>
      ))}
      {!wrong.length && <Status tone="good">{t('settings.keys.state.active')}</Status>}
      {!hasEnded(apiKey) && (
        <span className="key-item__more" title={expires_at ? dateTime(expires_at) : undefined}>
          {expires_at ? t('settings.keys.expires_when', { when: untilText(expires_at) }) : t('settings.keys.no_end')}
        </span>
      )}
      {wrong.map(({ label, why }) => (
        <span key={label} className="key-item__why">
          {why}
        </span>
      ))}
    </>
  );
}

interface KeyActions {
  roll: (key: ApiKey) => void;
  revoke: (key: ApiKey) => void;
  /** As a template. */
  keep: (key: ApiKey) => void;
}

function KeyMenu({ apiKey, roll, revoke, keep }: KeyActions & { apiKey: ApiKey }) {
  const href = `${LIST}/${apiKey.id}`;
  return (
    <DropdownMenu
      iconOnly
      icon="moreHorizontal"
      label={t('settings.keys.actions_for', { name: apiKey.name })}
      items={[
        apiKey.mine
          ? { label: t('settings.keys.edit'), icon: 'pencil', href }
          : { label: t('settings.keys.look'), icon: 'eye', href },
        apiKey.mine && { label: t('settings.keys.roll_ask'), icon: 'refresh', onSelect: () => roll(apiKey) },
        { label: t('settings.keys.export.menu'), icon: 'download', onSelect: () => openExport(apiKey) },
        { label: t('settings.keys.template.save_menu'), icon: 'bookmark', onSelect: () => keep(apiKey) },
        { separator: true },
        { label: t('settings.keys.revoke_ask'), icon: 'trash', danger: true, onSelect: () => revoke(apiKey) },
      ]}
    />
  );
}

// ---------------------------------------------------------------- what an assistant or a script is told

const claudeLine = (key: string) =>
  `claude mcp add --transport http finstats ${mcpUrl()} --header "Authorization: Bearer ${key}"`;
const curlLine = (key: string) => `curl -H "Authorization: Bearer ${key}" ${base()}/api/keys/verify`;
const mcpConfig = (key: string) =>
  JSON.stringify(
    { mcpServers: { finstats: { type: 'http', url: mcpUrl(), headers: { Authorization: `Bearer ${key}` } } } },
    null,
    2,
  );

/** One thing to do, with what to copy for it. */
const Told = ({ title, help, children }: { title: string; help?: string; children: ReactNode }) => (
  <div className="key-told">
    <h3 className="key-told__title">{title}</h3>
    {help && <p className="fui-field__help">{help}</p>}
    {children}
  </div>
);

const McpLines = ({ secret }: { secret: string }) => (
  <>
    <Told title={t('settings.mcp.claude')}>
      <CodeLine text={claudeLine(secret)} label={t('settings.mcp.copy_claude')} />
    </Told>
    <Told title={t('settings.mcp.others')}>
      <CodeBlock
        label={t('settings.mcp.others')}
        panes={[{ key: 'json', label: 'JSON', text: mcpConfig(secret), wrap: true }]}
      />
    </Told>
  </>
);

const Secret = ({ text, copy }: { text: string; copy: string }) => (
  <div className="key-line">
    <code className="mono key-token">{text}</code>
    <CopyButton text={text} label={copy} />
  </div>
);

/** The key itself, this once, and what to do with it. */
function FreshKeyCard({ apiKey, rolled, onDone }: { apiKey: FreshKey; rolled: boolean; onDone: () => void }) {
  const { key, name, permissions, starts_at } = apiKey;
  const tryIt = hasStarted(apiKey)
    ? t('settings.keys.fresh.try_help')
    : t('settings.keys.fresh.try_later', { when: dateTime(starts_at) });

  return (
    <Card
      id="key-fresh"
      className="key-fresh"
      title={
        <FocusedHeading>
          {rolled ? t('settings.keys.fresh.rolled', { name }) : t('settings.keys.fresh.made', { name })}
        </FocusedHeading>
      }
      sub={t('settings.keys.fresh.once')}
      actions={
        <Button size="sm" onClick={onDone}>
          <Icon name="check" size={13} />
          {t('settings.keys.fresh.done')}
        </Button>
      }
    >
      <div className="key-fresh__body">
        <Secret text={key} copy={t('settings.keys.copy_key')} />
        {isCalendarAlone(permissions) && (
          <Told title={t('settings.keys.fresh.subscribe')} help={t('settings.keys.fresh.subscribe_help')}>
            <Secret text={feedUrl(key)} copy={t('settings.keys.copy_address')} />
            {/* Only an administrator can set the address (it is one of the access settings), so only they are told to. */}
            {!me().public_url && isAdmin() && <p className="fui-field__help">{t('settings.keys.no_public_url')}</p>}
          </Told>
        )}
        <Told title={t('settings.keys.fresh.try')} help={tryIt}>
          <CodeLine text={curlLine(key)} />
        </Told>
        {!isCalendarAlone(permissions) && <McpLines secret={key} />}
      </div>
    </Card>
  );
}

function McpCard({ catalogue }: { catalogue: Catalogue }) {
  const template = catalogue.templates.some(({ key }) => key === 'assistant') ? '?template=assistant' : '';
  return (
    <Card
      id="mcp"
      title={t('settings.mcp.title')}
      sub={t('settings.mcp.sub')}
      actions={
        <Button size="sm" href={NEW + template}>
          <Icon name="plus" size={13} />
          {t('settings.mcp.make')}
        </Button>
      }
    >
      <div className="key-fresh__body">
        <p className="key-mcp__what">{t('settings.mcp.what')}</p>
        <Told title={t('settings.mcp.address')}>
          <CodeLine text={mcpUrl()} label={t('settings.keys.copy_address')} />
        </Told>
        <McpLines secret="fs_…" />
      </div>
    </Card>
  );
}

export const keys: SettingsSection = {
  key: 'keys',
  label: t('settings.sections.keys.label'),
  sub: t('settings.sections.keys.sub'),
  group: t('settings.groups.account'),
  icon: 'key',
  visible: () => true,
  entries: [
    { id: 'keys', label: t('settings.keys.title'), hint: t('settings.keys.keys_hint') },
    { id: 'key-new', label: t('settings.keys.make'), hint: t('settings.keys.make_hint') },
    { id: 'mcp', label: t('settings.mcp.title'), hint: t('settings.mcp.hint') },
  ],
  Section: KeysSection,
};
