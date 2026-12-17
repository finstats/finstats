// Settings → Public profile: a part of your own profile, at a link anyone can open without an account. Off for everyone
// until a Jellyfin administrator allows it; each section off until you turn it on; devices, addresses and file paths are
// never published, whatever is ticked here. The link is random and can be reset, which is the one way to take back a
// link already sent.

import { type FocusEvent, type KeyboardEvent, useEffect, useRef, useState } from 'react';
import { Avatar } from '@/components/media';
import { RelTime } from '@/components/time';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { Chip } from '@/components/ui/chip';
import { CopyButton } from '@/components/ui/copy';
import { PlainTable } from '@/components/ui/data-table';
import { ErrorState } from '@/components/ui/error';
import { InlineError } from '@/components/ui/field';
import { Icon } from '@/components/ui/icon';
import { SettingRow } from '@/components/ui/setting-row';
import { SkeletonRows } from '@/components/ui/skeleton';
import { api } from '@/lib/api';
import { DataView, useData } from '@/lib/data';
import { t } from '@/lib/i18n';
import { isAdmin, state } from '@/lib/state';
import {
  Confirm,
  couldntSave,
  Problem,
  SavedNote,
  type SettingsSection,
  SwitchRow,
  useArrival,
  useInTurn,
  useSave,
  useSettings,
} from './common';

type Part = 'totals' | 'habits' | 'recap' | 'recent';
/** What can be published, each by itself. */
const PARTS = (['totals', 'habits', 'recap', 'recent'] satisfies Part[]).map((key) => ({
  key,
  label: t(`settings.public.section.${key}.label`),
  help: t(`settings.public.section.${key}.help`),
}));

/** What somebody chose to publish. */
interface Choice {
  published: boolean;
  display_name: string;
  show_avatar: boolean;
  sections: Partial<Record<Part, boolean>>;
}
interface PublicProfile extends Omit<Choice, 'display_name'> {
  display_name?: string | null;
  /** Public profiles are allowed here. */
  server_enabled: boolean;
  /** Its link, once there is one. */
  url?: string | null;
}
/** A profile as the administrators see it. */
interface Published extends Omit<PublicProfile, 'server_enabled' | 'url'> {
  user_id: string;
  user_name: string;
  updated_at: number;
}

const choiceOf = ({ published, display_name, show_avatar, sections }: PublicProfile): Choice => ({
  published,
  display_name: display_name || '',
  show_avatar,
  sections,
});

const absolute = (url: string) => (/^https?:\/\//.test(url) ? url : location.origin + url);
const pathOf = (url: string) => url.replace(/^https?:\/\/[^/]+/, '');

function PublicSection() {
  const mine = useData<PublicProfile>((signal) => api.get('/me/public-profile', null, { signal }));
  useArrival(mine.data !== undefined);

  return (
    <>
      {isAdmin() && <ServerCard onChanged={mine.reload} />}
      <Card id="public-mine" title={t('settings.public.yours')} sub={t('settings.public.yours_sub')}>
        <DataView view={mine} className="net-stack" skeleton={<SkeletonRows count={3} />}>
          {(profile) => {
            if (profile.server_enabled) return <OwnProfile profile={profile} onChanged={mine.show} />;
            return (
              <p className="fui-field__help">
                {isAdmin() ? t('settings.public.allow_above') : t('settings.public.not_allowed')}
              </p>
            );
          }}
        </DataView>
      </Card>
    </>
  );
}

// ---------------------------------------------------------------- for an administrator: whether, and who

function ServerCard({ onChanged }: { onChanged: () => void }) {
  const settings = useSettings();
  const list = useData<{ profiles: Published[] }>((signal) => api.get('/public-profiles', null, { signal }));
  const [error, setError] = useState<string | null>(null);
  const reload = () => {
    void list.reload();
    onChanged();
  };

  async function takeDown(user: string) {
    setError(null);
    try {
      await api.del(`/public-profiles/${user}`);
    } catch (e) {
      setError((e as Error).message);
    }
    reload();
  }

  function content() {
    const failed = settings.error ?? list.error;
    if (failed)
      return (
        <ErrorState
          error={failed}
          onRetry={() => {
            void settings.reload();
            void list.reload();
          }}
        />
      );
    if (!settings.data || !list.data) return settings.waiting && <SkeletonRows count={2} />;
    return (
      <>
        <SwitchRow
          id="public_profiles"
          label={t('settings.public.allow')}
          help={t('settings.public.allow_help')}
          checked={!!settings.data.public_profiles}
          onSave={async (on) => {
            await settings.save({ public_profiles: on });
            reload();
          }}
        />
        {list.data.profiles.length > 0 && <PublishedTable profiles={list.data.profiles} onTakeDown={takeDown} />}
        {error && <InlineError id="pub-list-err">{error}</InlineError>}
      </>
    );
  }
  return (
    <Card id="public-server" title={t('settings.public.server_title')} sub={t('settings.public.server_sub')}>
      <div className="net-stack">{content()}</div>
    </Card>
  );
}

function PublishedTable({
  profiles,
  onTakeDown,
}: {
  profiles: Published[];
  onTakeDown: (user: string) => Promise<void>;
}) {
  return (
    <PlainTable
      dense
      className="pub-list"
      rows={profiles}
      rowKey={(profile) => profile.user_id}
      columns={[
        {
          key: 'who',
          header: t('settings.public.col_who'),
          cell: ({ user_id, user_name }) => (
            <span className="user-cell">
              <Avatar id={user_id} name={user_name} size={20} />
              {user_name}
            </span>
          ),
        },
        {
          key: 'shown_as',
          header: t('settings.public.col_shown_as'),
          cell: ({ display_name }) => display_name || <span className="muted">{t('settings.public.no_name')}</span>,
        },
        {
          key: 'sections',
          header: t('settings.public.col_sections'),
          cell: (profile) => <PublishedParts {...profile} />,
        },
        {
          key: 'changed',
          header: t('settings.public.col_changed'),
          cell: ({ updated_at }) => <RelTime at={updated_at} />,
        },
        {
          key: 'actions',
          header: <span className="sr-only">{t('settings.public.col_actions')}</span>,
          sort: false,
          cell: ({ published, user_id }) => published && <TakeDown onTakeDown={() => onTakeDown(user_id)} />,
        },
      ]}
    />
  );
}

function PublishedParts({ published, sections }: Published) {
  if (!published) return <span className="muted">{t('settings.public.not_published')}</span>;
  return PARTS.filter(({ key }) => sections[key]).map(({ key, label }) => <Chip key={key}>{label}</Chip>);
}

function TakeDown({ onTakeDown }: { onTakeDown: () => Promise<void> }) {
  const [asking, setAsking] = useState(false);
  return (
    <div className="backup-actions">
      {asking ? (
        <Confirm
          question={t('settings.public.take_down_confirm')}
          yes={t('settings.public.take_down')}
          doing={t('settings.public.taking_down')}
          onYes={async () => {
            await onTakeDown();
            setAsking(false);
          }}
          onCancel={() => setAsking(false)}
        />
      ) : (
        <Button size="sm" variant="ghost" tone="danger" onClick={() => setAsking(true)}>
          {t('settings.public.take_down_ask')}
        </Button>
      )}
    </div>
  );
}

// ---------------------------------------------------------------- one's own

/** Like every switch in Settings, each of these saves itself and says so beside itself; the name saves when you leave the
 *  field. One request each, carrying the whole choice as it now stands. */
function OwnProfile({ profile, onChanged }: { profile: PublicProfile; onChanged: (profile: PublicProfile) => void }) {
  const inTurn = useInTurn();
  const saved = useRef(profile);
  useEffect(() => {
    saved.current = profile;
  }, [profile]);
  // The browser keeps a card for an hour; a preview drawn after a change asks under a new address.
  const [drawnAt, setDrawnAt] = useState(Date.now);

  function changed(now: PublicProfile) {
    saved.current = now;
    setDrawnAt(Date.now());
    onChanged(now);
  }
  const save = (patch: Partial<Choice>) =>
    inTurn(async () => {
      const now = choiceOf(saved.current);
      changed(
        await api.put('/me/public-profile', { ...now, ...patch, sections: { ...now.sections, ...patch.sections } }),
      );
    });

  return (
    <>
      <div>{profile.url && <LinkBox url={profile.url} published={profile.published} onReset={changed} />}</div>
      <div className="fui-setting-row__rows" id="pub-form">
        <SwitchRow
          id="pub-published-row"
          switchId="pub-published"
          label={t('settings.public.publish')}
          help={t('settings.public.publish_help')}
          checked={profile.published}
          onSave={(published) => save({ published })}
        />
        <NameRow name={profile.display_name || ''} onSave={(display_name) => save({ display_name })} />
        <SwitchRow
          id="pub-avatar-row"
          switchId="pub-avatar"
          label={t('settings.public.avatar')}
          help={t('settings.public.avatar_help')}
          checked={profile.show_avatar}
          onSave={(show_avatar) => save({ show_avatar })}
        />
        {PARTS.map(({ key, label, help }) => (
          <SwitchRow
            key={key}
            id={`pub-${key}-row`}
            switchId={`pub-${key}`}
            label={label}
            help={help}
            checked={!!profile.sections[key]}
            onSave={(on) => save({ sections: { [key]: on } })}
          />
        ))}
      </div>
      <div>{profile.url && <Preview profile={profile} path={pathOf(profile.url)} drawnAt={drawnAt} />}</div>
    </>
  );
}

function NameRow({ name, onSave }: { name: string; onSave: (name: string) => Promise<unknown> }) {
  const saving = useSave();

  function leave(e: FocusEvent<HTMLInputElement>) {
    const typed = e.currentTarget.value.trim();
    if (typed !== name) void saving.run(() => onSave(typed));
  }
  function onKeyDown(e: KeyboardEvent<HTMLInputElement>) {
    if (e.key !== 'Enter') return;
    e.preventDefault();
    e.currentTarget.blur();
  }

  return (
    <SettingRow
      id="pub-name-row"
      label={t('settings.public.name')}
      labelFor="pub-name"
      help={t('settings.public.name_help')}
      error={<Problem id="pub-err">{couldntSave(saving.error)}</Problem>}
    >
      <SavedNote saved={saving.saved} busy={saving.busy} />
      <input
        className="fui-field__input"
        id="pub-name"
        name="pub-name"
        type="text"
        maxLength={60}
        autoComplete="off"
        placeholder={t('settings.public.name_placeholder')}
        aria-describedby="pub-name-row-help"
        defaultValue={name}
        onBlur={leave}
        onKeyDown={onKeyDown}
      />
    </SettingRow>
  );
}

interface LinkBoxProps {
  url: string;
  published: boolean;
  onReset: (profile: PublicProfile) => void;
}

/** The link, and the way to take it back: another one, after which this one opens nothing. */
function LinkBox({ url, published, onReset }: LinkBoxProps) {
  const [asking, setAsking] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function reset() {
    setError(null);
    try {
      onReset(await api.post('/me/public-profile/reset', {}));
    } catch (e) {
      setError((e as Error).message);
    }
    setAsking(false);
  }

  return (
    <>
      <div className="pub-link-box">
        <div className="fui-setting-row__label">
          {published ? t('settings.public.your_link') : t('settings.public.your_link_unpublished')}
        </div>
        <div className="key-line pub-link">
          <code className="mono key-token">{absolute(url)}</code>
          <CopyButton text={absolute(url)} label={t('settings.public.copy_link')} />
          {published && (
            <Button size="sm" variant="ghost" href={pathOf(url)} target="_blank" rel="noopener">
              <Icon name="external" size={13} />
              {t('settings.public.open')}
            </Button>
          )}
        </div>
        <div className="backup-actions">
          {asking ? (
            <Confirm
              question={t('settings.public.reset_confirm')}
              yes={t('settings.public.reset')}
              doing={t('settings.public.resetting')}
              onYes={reset}
              onCancel={() => setAsking(false)}
            />
          ) : (
            <Button size="sm" variant="ghost" onClick={() => setAsking(true)}>
              {t('settings.public.reset_ask')}
            </Button>
          )}
        </div>
      </div>
      {error && <InlineError id="pub-list-err">{error}</InlineError>}
    </>
  );
}

interface PreviewProps {
  profile: PublicProfile;
  /** Its page's. */
  path: string;
  drawnAt: number;
}

/** What a chat app shows under the link: below the switches, so saving one never moves the row you pressed. */
function Preview({ profile: { published, sections }, path, drawnAt }: PreviewProps) {
  if (!published) return null;
  const cards = [
    (sections.totals || sections.habits) && {
      label: t('settings.public.profile_card'),
      src: `${path}/card.png?v=${drawnAt}`,
    },
    sections.recap && { label: t('settings.public.year_card'), src: `${path}/card.png?kind=recap&v=${drawnAt}` },
  ].filter((card) => !!card);
  if (!cards.length) return null;

  return (
    <div className="pub-preview">
      {cards.map(({ label, src }) => (
        <figure key={label}>
          <img src={src} alt={t('settings.public.card_alt', { card: label })} loading="lazy" width={600} height={315} />
          <figcaption className="fui-field__help">
            {label} ·{' '}
            <a href={src} download="">
              {t('settings.public.download')}
            </a>
          </figcaption>
        </figure>
      ))}
    </div>
  );
}

export const publicProfile: SettingsSection = {
  key: 'public',
  label: t('settings.sections.public.label'),
  sub: t('settings.sections.public.sub'),
  group: t('settings.groups.account'),
  icon: 'globe',
  visible: () => isAdmin() || !!state.user?.features?.public_profiles,
  entries: [
    { id: 'public-mine', label: t('settings.public.yours'), hint: t('settings.public.yours_hint') },
    { id: 'public_profiles', label: t('settings.public.allow'), hint: t('settings.public.allow_hint') },
  ],
  Section: PublicSection,
};
