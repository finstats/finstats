// Settings → Connections: Sonarr, Radarr, Seerr and the torrent clients. Jellyfin administrators only. A connection is
// tested before it is saved (the server does that too), and a key or password is write-only: the API says whether one is
// stored, never what it is.

import { type FormEvent, useEffect, useState } from 'react';
import { Status } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Chip } from '@/components/ui/chip';
import { FormField, InlineError } from '@/components/ui/field';
import { Icon } from '@/components/ui/icon';
import { SkeletonRows } from '@/components/ui/skeleton';
import { api, type ApiError } from '@/lib/api';
import { DataView, useData } from '@/lib/data';
import { dateTime, relTime } from '@/lib/format';
import { useEvery, useSignal } from '@/lib/hooks';
import { t, tNode } from '@/lib/i18n';
import { state } from '@/lib/state';
import { Check, Confirm, Field, Problem, useArrival, useForm } from '@/settings/common';

interface Service {
  id: number;
  kind: string;
  /** What its kind is called; `name` is its own. */
  label: string;
  name: string;
  url: string;
  version?: string | null;
  enabled: boolean;
  has_secret: boolean;
  accept_invalid_certs: boolean;
  last_ok_at?: number | null;
  last_error?: string | null;
}
interface Kind {
  key: string;
  label: string;
  what: string;
  example: string;
}
interface Services {
  services: Service[];
  kinds: Kind[];
}

/** The kinds the catalogue has words for; another is described in the server's. */
const KNOWN = ['sonarr', 'radarr', 'seerr'];
const REFRESH_MS = 30_000;

/** Which pages there are depends on what is connected: ask again who we are and what there is. */
async function readWhatThereIs(): Promise<void> {
  try {
    state.user = (await api.get('/auth/me')).user;
  } catch {
    /* the next navigation will */
  }
}

export function ConnectionsPanel() {
  const signal = useSignal();
  const view = useData<Services>((signal) => api.get('/services', null, { signal }));
  const [editing, setEditing] = useState<number | 'new' | null>(null);
  const close = () => setEditing(null);

  useArrival(view.data !== undefined);
  useEvery(
    async () => {
      if (editing === null) view.show(await api.get('/services', null, { signal }));
    },
    REFRESH_MS,
    { visibleOnly: true },
  );

  return (
    <DataView view={view} className="net-stack" skeleton={<SkeletonRows count={2} />}>
      {({ services, kinds }) => (
        <>
          <p className="fui-field__help">{t('connections.intro')}</p>
          {services.length ? (
            <ul className="conn-list">
              {services.map((service) => (
                <ServiceRow
                  key={service.id}
                  service={service}
                  onEdit={() => setEditing(service.id)}
                  onChanged={view.show}
                />
              ))}
            </ul>
          ) : (
            <p className="fui-field__help">{t('connections.none_yet')}</p>
          )}
          {editing === null ? (
            <div className="form-actions">
              <Button onClick={() => setEditing('new')}>
                <Icon name="plus" size={14} />
                {t('connections.add')}
              </Button>
            </div>
          ) : (
            <ServiceForm
              key={editing}
              kinds={kinds}
              existing={services.find((service) => service.id === editing)}
              onSaved={(now) => {
                view.show(now);
                close();
              }}
              onCancel={close}
            />
          )}
        </>
      )}
    </DataView>
  );
}

// ---------------------------------------------------------------- the list

interface ServiceRowProps {
  service: Service;
  onEdit: () => void;
  onChanged: (services: Services) => void;
}

function ServiceRow({ service, onEdit, onChanged }: ServiceRowProps) {
  const { id, name, label, url } = service;
  const [asking, setAsking] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function remove() {
    setError(null);
    try {
      const left = await api.del(`/services/${id}`);
      await readWhatThereIs();
      onChanged(left);
    } catch (e) {
      setError((e as Error).message);
    }
    setAsking(false);
  }

  return (
    <li className="conn-row">
      <div className="conn-main">
        <div className="conn-name">
          <strong>{name}</strong>
          {name !== label && <Chip>{label}</Chip>}
        </div>
        <div className="conn-url mono">{url}</div>
        <div className="conn-status">
          <ServiceStatus service={service} />
        </div>
        {error && <InlineError id={`conn-err-${id}`}>{error}</InlineError>}
      </div>
      <div className="conn-actions">
        {asking ? (
          <Confirm
            question={t('connections.remove_confirm')}
            yes={t('connections.remove')}
            doing={t('connections.removing')}
            onYes={remove}
            onCancel={() => setAsking(false)}
          />
        ) : (
          <>
            <Button size="sm" onClick={onEdit}>
              {t('connections.edit')}
            </Button>
            <Button size="sm" variant="ghost" tone="danger" onClick={() => setAsking(true)}>
              {t('connections.remove_ask')}
            </Button>
          </>
        )}
      </div>
    </li>
  );
}

function ServiceStatus({ service: { enabled, last_error, last_ok_at, version } }: { service: Service }) {
  if (!enabled) return <Status line icon="minus">{t('connections.switched_off')}</Status>;
  if (last_error)
    return (
      <Status line tone="critical">
        <span>{t('connections.not_answering', { error: last_error })}</span>
      </Status>
    );
  if (!last_ok_at) return <Status line icon="clock">{t('connections.not_checked')}</Status>;
  return (
    <Status line tone="good">
      <span>
        {t('connections.connected')}
        {version && <span className="mono"> · {version}</span>}
        {' · '}
        {tNode('connections.checked', { when: <span title={dateTime(last_ok_at)}>{relTime(last_ok_at)}</span> })}
      </span>
    </Status>
  );
}

// ---------------------------------------------------------------- adding one, and changing one

interface ServiceFormProps {
  kinds: Kind[];
  /** The one being changed. */
  existing?: Service;
  onSaved: (services: Services) => void;
  onCancel: () => void;
}

function ServiceForm({ kinds, existing, onSaved, onCancel }: ServiceFormProps) {
  const form = useForm<'url' | 'secret'>('conn');
  const [kind, setKind] = useState(() => kinds.find((one) => one.key === existing?.kind) ?? kinds[0]!);
  const [busy, setBusy] = useState<'test' | 'save' | null>(null);
  const [answered, setAnswered] = useState<{ app?: string; version?: string } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const stored = !!existing?.has_secret;
  const known = KNOWN.includes(kind.key);
  useEffect(() => form.focus(existing ? 'name' : 'kind'), []);

  function wrong() {
    return {
      ...(!form.value('url').trim() && {
        url: t('connections.enter_address', { service: kind.label, example: kind.example }),
      }),
      ...(!form.value('secret') && !stored && { secret: t('connections.enter_key') }),
    };
  }
  function body() {
    const secret = form.value('secret');
    return {
      kind: kind.key,
      name: form.text('name'),
      url: form.text('url'),
      accept_invalid_certs: form.checked('certs'),
      enabled: existing ? form.checked('enabled') : true,
      ...(secret && { secret }),
      ...(existing && { id: existing.id }),
    };
  }
  /** The server says which field an error is about; where it does not, the address is what could not be reached. */
  function refused({ field, message, status }: ApiError) {
    const text = message || t('connections.went_wrong');
    if (field === 'url' || field === 'secret') return form.refuse({ [field]: text });
    if (/API key/i.test(text)) return form.refuse({ secret: text });
    if (status === 400 || status === 502) return form.refuse({ url: text });
    setError(text);
  }
  async function send(what: 'test' | 'save', request: () => Promise<void>) {
    setError(null);
    setAnswered(null);
    const errors = wrong();
    form.refuse(errors);
    if (Object.keys(errors).length) return;
    setBusy(what);
    try {
      await request();
    } catch (e) {
      refused(e as ApiError);
    }
    setBusy(null);
  }
  const test = () => send('test', async () => setAnswered(await api.post('/services/test', body())));
  const save = () =>
    send('save', async () => {
      const now = existing ? await api.put(`/services/${existing.id}`, body()) : await api.post('/services', body());
      await readWhatThereIs();
      onSaved(now);
    });

  const typing = (field: 'url' | 'secret') => {
    const { onChange, ...props } = form.field(field);
    return {
      ...props,
      onChange: () => {
        onChange();
        setAnswered(null);
      },
    };
  };
  const secretHelp = [stored && t('connections.keep_secret'), known && t(`connections.secret_help.${kind.key}`)];

  return (
    <form
      ref={form.ref}
      className="conn-form"
      noValidate
      onSubmit={(e: FormEvent) => {
        e.preventDefault();
        void save();
      }}
    >
      <h3 className="conn-form-title">
        {existing ? t('connections.edit_title', { name: existing.name }) : t('connections.add')}
      </h3>
      <div className="form-grid">
        <Field
          id="conn-kind"
          label={t('connections.service')}
          help={known ? t(`connections.kind.${kind.key}`) : kind.what}
        >
          <select
            className="fui-field__input"
            id="conn-kind"
            aria-describedby="conn-kind-help"
            disabled={!!existing}
            value={kind.key}
            onChange={(e) => {
              setKind(kinds.find((one) => one.key === e.currentTarget.value)!);
              setAnswered(null);
            }}
          >
            {kinds.map(({ key, label }) => (
              <option key={key} value={key}>
                {label}
              </option>
            ))}
          </select>
        </Field>
        <FormField
          id="conn-name"
          label={t('connections.name_label')}
          help={t('connections.name_help')}
          autoComplete="off"
          defaultValue={existing?.name}
        />
        <FormField
          {...typing('url')}
          label={t('connections.address')}
          inputMode="url"
          autoComplete="off"
          placeholder={kind.example}
          defaultValue={existing?.url}
        />
        <FormField
          {...typing('secret')}
          label={t('connections.api_key')}
          help={secretHelp.filter(Boolean).join(' ')}
          type="password"
          autoComplete="new-password"
          placeholder={stored ? t('connections.unchanged') : ''}
        />
        <div className="fui-field">
          <Check
            id="conn-certs"
            help={t('connections.self_signed_help')}
            defaultChecked={existing?.accept_invalid_certs}
          >
            {t('connections.self_signed')}
          </Check>
          {existing && (
            <Check id="conn-enabled" defaultChecked={existing.enabled}>
              {t('connections.switched_on')}
            </Check>
          )}
        </div>
      </div>
      <div aria-live="polite">{answered && <Answered {...answered} kind={kind} />}</div>
      <Problem id="conn-form-err">{error}</Problem>
      <div className="form-actions">
        <Button variant="primary" type="submit" busy={busy === 'save' && t('connections.testing')}>
          {existing ? t('common.save') : t('connections.test_and_save')}
        </Button>
        <Button busy={busy === 'test' && t('connections.testing')} onClick={test}>
          {t('connections.test')}
        </Button>
        <Button variant="ghost" onClick={onCancel}>
          {t('common.cancel')}
        </Button>
      </div>
    </form>
  );
}

function Answered({ app, version, kind }: { app?: string; version?: string; kind: Kind }) {
  return (
    <p className="fui-badge--status fui-badge--good test-ok">
      <Icon name="check" size={14} />
      <span>
        {tNode('connections.connected_to', { app: <strong>{app || kind.label}</strong> })}
        {version && <span className="mono"> · {version}</span>}
      </span>
    </p>
  );
}
