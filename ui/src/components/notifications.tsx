// Settings → Notifications: where what FinStats finds is sent. A destination belongs either to the server (Jellyfin
// administrators) or to one person, and a person's own destination is only ever sent what they may already see in the
// app. The server decides that; this only draws it.

import { useState } from 'react';
import { DestinationForm } from '@/components/notifications/form';
import { type SentEvent, SentTable } from '@/components/notifications/history';
import { type Catalogue, channelName, type Destination } from '@/components/notifications/words';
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
import { can, isAdmin, me } from '@/lib/state';
import { Confirm, useArrival, useForm } from '@/settings/common';

/** Who sees the section at all. The server enforces the same rule on every endpoint. */
export const mayNotify = () => isAdmin() || can('notify');

interface Notifications {
  targets: Destination[];
  catalogue: Catalogue;
  public_url?: string | null;
  can_add_server: boolean;
}

const REFRESH_MS = 30_000;
const loadNotifications = async (signal: AbortSignal): Promise<[Notifications, SentEvent[]]> => {
  const [now, sent] = await Promise.all([
    api.get('/notifications', null, { signal }),
    api.get('/notifications/history', { limit: 25 }, { signal }),
  ]);
  return [now, sent.events || []];
};

export function NotificationsPanel() {
  const signal = useSignal();
  const view = useData(loadNotifications);
  const [editing, setEditing] = useState<number | 'new' | null>(null);
  const close = () => setEditing(null);

  useArrival(view.data !== undefined);
  useEvery(
    async () => {
      if (editing === null) view.show(await loadNotifications(signal));
    },
    REFRESH_MS,
    { visibleOnly: true },
  );

  return (
    <DataView view={view} className="net-stack" skeleton={<SkeletonRows count={2} />}>
      {([{ targets, catalogue, public_url, can_add_server }, sent]) => (
        <>
          <p className="fui-field__help">{isAdmin() ? t('notifications.intro_admin') : t('notifications.intro_own')}</p>
          {isAdmin() && <PublicAddress address={public_url} />}
          {targets.length ? (
            <ul className="conn-list">
              {targets.map((target) => (
                <DestinationRow
                  key={target.id}
                  destination={target}
                  kindsOfEvent={catalogue.events.length}
                  onEdit={() => setEditing(target.id)}
                  onChanged={view.reload}
                />
              ))}
            </ul>
          ) : (
            <p className="fui-field__help">{t('notifications.none_yet')}</p>
          )}
          {editing === null ? (
            <div className="form-actions">
              <Button onClick={() => setEditing('new')}>
                <Icon name="plus" size={14} />
                {t('notifications.add_title')}
              </Button>
            </div>
          ) : (
            <DestinationForm
              key={editing}
              catalogue={catalogue}
              existing={targets.find(({ id }) => id === editing)}
              canAddServer={can_add_server}
              onSaved={async () => {
                await view.reload();
                close();
              }}
              onCancel={close}
            />
          )}
          <div>
            <h3 className="section-label">{t('notifications.recently_sent')}</h3>
            <SentTable events={sent} />
          </div>
        </>
      )}
    </DataView>
  );
}

/** FinStats' own address, for the links in what is sent. */
function PublicAddress({ address }: { address?: string | null }) {
  const form = useForm<'url'>('notify-public');
  const [saving, setSaving] = useState(false);

  async function save() {
    const typed = form.text('url');
    setSaving(true);
    try {
      await api.put('/settings', { public_url: typed });
      // What this page was told at its start: the API keys make a calendar's address with it, in this tab too.
      me().public_url = typed.replace(/\/+$/, '') || null;
      form.accept();
    } catch (e) {
      form.refuse({ url: (e as ApiError).message });
    }
    setSaving(false);
  }

  return (
    <form
      ref={form.ref}
      className="notify-public"
      noValidate
      onSubmit={(e) => {
        e.preventDefault();
        void save();
      }}
    >
      <FormField
        {...form.field('url')}
        label={t('notifications.public_url')}
        help={t('notifications.public_url_help')}
        inputMode="url"
        autoComplete="off"
        placeholder="https://finstats.example"
        defaultValue={address || ''}
      />
      <div className="form-actions">
        <Button size="sm" busy={saving && t('notifications.saving')} onClick={save}>
          {t('common.save')}
        </Button>
      </div>
    </form>
  );
}

interface DestinationRowProps {
  destination: Destination;
  /** How many kinds of event there are to tick. */
  kindsOfEvent: number;
  onEdit: () => void;
  onChanged: () => Promise<void>;
}

function DestinationRow({ destination, kindsOfEvent, onEdit, onChanged }: DestinationRowProps) {
  const { id, name, kind, label, shown, scope, events, with_addresses, min_severity } = destination;
  const [asking, setAsking] = useState(false);
  const [testing, setTesting] = useState(false);
  const [outcome, setOutcome] = useState<{ ok: boolean; text: string } | null>(null);

  async function test() {
    setTesting(true);
    try {
      const { ok, error } = await api.post(`/notifications/targets/${id}/test`);
      setOutcome({ ok, text: ok ? t('notifications.test_sent') : error });
    } catch (e) {
      setOutcome({ ok: false, text: (e as Error).message });
    }
    setTesting(false);
    await onChanged();
  }
  async function remove() {
    setOutcome(null);
    try {
      await api.del(`/notifications/targets/${id}`);
    } catch (e) {
      setOutcome({ ok: false, text: (e as Error).message });
    }
    await onChanged();
    setAsking(false);
  }

  const about = [
    t('notifications.events_ticked', { ticked: events.length, total: kindsOfEvent }),
    with_addresses && t('notifications.addresses_included'),
    min_severity !== 'info' && t(`notifications.severity_above.${min_severity}`),
  ];

  return (
    <li className="conn-row">
      <div className="conn-main">
        <div className="conn-name">
          <strong>{name}</strong>
          <Chip>{channelName(kind, label)}</Chip>
          {scope === 'me' && <Chip>{whose(destination)}</Chip>}
        </div>
        <div className="conn-url mono">{shown}</div>
        <div className="conn-status">
          <DestinationStatus destination={destination} />
        </div>
        <p className="fui-field__help">{about.filter(Boolean).join(' · ')}</p>
        {outcome?.ok && <Status tone="good">{outcome.text}</Status>}
        {outcome?.ok === false && <InlineError id={`notify-err-${id}`}>{outcome.text}</InlineError>}
      </div>
      <div className="conn-actions">
        {asking ? (
          <Confirm
            question={t('notifications.remove_confirm')}
            yes={t('notifications.remove')}
            doing={t('notifications.removing')}
            onYes={remove}
            onCancel={() => setAsking(false)}
          />
        ) : (
          <>
            <Button size="sm" busy={testing && t('notifications.sending')} onClick={test}>
              {t('notifications.test')}
            </Button>
            <Button
              size="sm"
              onClick={() => {
                setOutcome(null);
                onEdit();
              }}
            >
              {t('notifications.edit')}
            </Button>
            <Button size="sm" variant="ghost" tone="danger" onClick={() => setAsking(true)}>
              {t('notifications.remove_ask')}
            </Button>
          </>
        )}
      </div>
    </li>
  );
}

/** Whose a personal destination is: an administrator sees other people's too. */
function whose({ owner_id, owner_name }: Destination): string {
  if (owner_id === me().id) return t('notifications.yours');
  return owner_name ? t('notifications.owners', { name: owner_name }) : t('notifications.somebodys');
}

function DestinationStatus({ destination: { enabled, last_error, last_ok_at } }: { destination: Destination }) {
  if (!enabled) return <Status line icon="minus">{t('notifications.switched_off')}</Status>;
  if (last_error)
    return (
      <Status line tone="critical">
        <span>{t('notifications.last_failed', { error: last_error })}</span>
      </Status>
    );
  if (!last_ok_at) return <Status line icon="clock">{t('notifications.nothing_sent')}</Status>;
  return (
    <Status line tone="good">
      <span>
        {tNode('notifications.last_ok', { when: <span title={dateTime(last_ok_at)}>{relTime(last_ok_at)}</span> })}
      </span>
    </Status>
  );
}
