// Settings → Jellyfin: the server FinStats reads from, and how the collector is being told about it.

import { type KeyboardEvent, useRef } from 'react';
import { Status } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Fact, Facts } from '@/components/ui/facts';
import { SettingRow } from '@/components/ui/setting-row';
import { dateTime, relTime } from '@/lib/format';
import { t } from '@/lib/i18n';
import { can, isAdmin } from '@/lib/state';
import { Problem, SavedNote, SettingsCard, type SettingsSection, useSave, useSettings, useTasks } from './common';

/** How reading from Jellyfin goes, as `/api/tasks` tells of it. */
interface Collector {
  connected: boolean;
  error?: string | null;
  active_sessions: number;
  last_poll_at?: number | null;
  /** Jellyfin says when something starts, over its live connection. */
  socket_live?: boolean;
  socket_error?: string | null;
  transport?: string;
}

function JellyfinSection() {
  const settings = useSettings();
  const collector: Collector | undefined = useTasks().data?.collector;

  return (
    <SettingsCard
      view={settings}
      skeleton={2}
      id="jellyfin"
      title={t('settings.jellyfin.connection')}
      sub={t('settings.jellyfin.connection_sub')}
    >
      {(now) => (
        <>
          <Connection settings={now} collector={collector} />
          <PeopleAddress settings={now} onSave={settings.save} />
        </>
      )}
    </SettingsCard>
  );
}

function Connection({ settings, collector }: { settings: any; collector?: Collector }) {
  const { connected, last_poll_at, socket_live, socket_error, transport } = collector ?? {};
  const intervals = { active: settings.active_interval_s, idle: settings.idle_interval_s };

  return (
    <div>
      <Facts>
        <Fact label={t('settings.jellyfin.server')}>{settings.server_name}</Fact>
        {settings.jellyfin_url && (
          <Fact label={t('settings.jellyfin.address')} mono>
            {settings.jellyfin_url}
          </Fact>
        )}
        <Fact label={t('settings.jellyfin.version')} mono>
          {settings.server_version}
        </Fact>
        <Fact label={t('settings.jellyfin.collector')}>
          <CollectorStatus collector={collector} />
        </Fact>
        {connected && (
          <Fact label={t('settings.jellyfin.how')}>
            {socket_live ? (
              <Status tone="good" icon="activity">
                {t('settings.jellyfin.told_live')}
              </Status>
            ) : (
              <Status tone="warning" icon="clock">
                {t('settings.jellyfin.asked_every', intervals)}
              </Status>
            )}
          </Fact>
        )}
        {!!last_poll_at && (
          <Fact label={t('settings.jellyfin.last_checked')} mono>
            <span title={dateTime(last_poll_at)}>{relTime(last_poll_at)}</span>
          </Fact>
        )}
        {socket_live && (
          <Fact label={t('settings.jellyfin.asking_now')}>
            {transport === 'poll' ? t('settings.jellyfin.asking_yes') : t('settings.jellyfin.asking_no')}
          </Fact>
        )}
      </Facts>
      <div className="fui-setting-row__notes">
        {/* With the live connection carrying, each does the half it is good at: Jellyfin says when something starts, and
            FinStats asks for the detail while it plays. */}
        {socket_live && (
          <p className="fui-field__help">{t('settings.jellyfin.live_note', { active: intervals.active })}</p>
        )}
        {!socket_live && socket_error && (
          <p className="fui-field__help">{t('settings.jellyfin.socket_error', { error: socket_error })}</p>
        )}
        <p className="fui-field__help">{t('settings.jellyfin.own_key')}</p>
      </div>
    </div>
  );
}

function CollectorStatus({ collector }: { collector?: Collector }) {
  if (!collector) return <span className="muted">{t('settings.jellyfin.checking')}</span>;
  const { connected, active_sessions, error } = collector;
  if (connected) return <Status tone="good">{t('settings.jellyfin.connected', { count: active_sessions })}</Status>;
  return (
    <Status tone="critical">
      {error ? t('settings.jellyfin.not_connected_because', { error }) : t('settings.jellyfin.not_connected')}
    </Status>
  );
}

interface PeopleAddressProps {
  settings: any;
  onSave: (patch: { jellyfin_public_url: string }) => Promise<unknown>;
}

/** Where "Open in Jellyfin" points. Only a Jellyfin administrator may change it: it is a link everyone follows. */
function PeopleAddress({ settings, onSave }: PeopleAddressProps) {
  const input = useRef<HTMLInputElement>(null);
  const saving = useSave();
  const save = () => saving.run(() => onSave({ jellyfin_public_url: input.current!.value.trim() }));

  function onKeyDown(e: KeyboardEvent) {
    if (e.key !== 'Enter') return;
    e.preventDefault();
    void save();
  }

  return (
    <div>
      <SettingRow
        id="jellyfin_public_url"
        label={t('settings.jellyfin.public_url')}
        labelFor="f-jellyfin_public_url"
        help={t('settings.jellyfin.public_url_help')}
        error={<Problem id="jellyfin_public_url-err">{saving.error?.message}</Problem>}
      >
        <div className="fui-field__row">
          <SavedNote saved={saving.saved} />
          <input
            ref={input}
            className="fui-field__input"
            id="f-jellyfin_public_url"
            type="url"
            inputMode="url"
            autoComplete="off"
            spellCheck="false"
            placeholder={settings.jellyfin_url || 'https://jellyfin.example.com'}
            disabled={!isAdmin()}
            aria-describedby="jellyfin_public_url-help"
            defaultValue={settings.jellyfin_public_url || ''}
            onKeyDown={onKeyDown}
          />
          {isAdmin() && (
            <Button size="sm" busy={saving.busy && t('settings.common.saving')} onClick={save}>
              {t('common.save')}
            </Button>
          )}
        </div>
      </SettingRow>
    </div>
  );
}

export const jellyfin: SettingsSection = {
  key: 'jellyfin',
  label: t('settings.sections.jellyfin.label'),
  sub: t('settings.sections.jellyfin.sub'),
  icon: 'server',
  visible: () => can('manage'),
  entries: [
    { id: 'jellyfin', label: t('settings.jellyfin.connection'), hint: t('settings.jellyfin.connection_hint') },
    {
      id: 'jellyfin_public_url',
      label: t('settings.jellyfin.public_url'),
      hint: t('settings.jellyfin.public_url_hint'),
    },
  ],
  Section: JellyfinSection,
};
