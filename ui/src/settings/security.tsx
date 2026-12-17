// Settings → Security: where addresses are placed, and what counts as impossible travel.

import { Button } from '@/components/ui/button';
import { Icon } from '@/components/ui/icon';
import { SettingRow } from '@/components/ui/setting-row';
import { api } from '@/lib/api';
import { dateOnly } from '@/lib/format';
import { t, tNode } from '@/lib/i18n';
import { can } from '@/lib/state';
import {
  isRunning,
  type NumberField,
  NumberForm,
  Problem,
  SettingsCard,
  type SettingsSection,
  type Task,
  useFinished,
  useSave,
  useSettings,
  useTasks,
} from './common';
import { triggerWords } from './task-words';

const TRAVEL_FIELDS: NumberField[] = [
  {
    key: 'travel_speed_kmh',
    label: t('settings.security.speed'),
    unit: 'km/h',
    min: 100,
    max: 5000,
    help: t('settings.security.speed_help'),
  },
  {
    key: 'travel_min_km',
    label: t('settings.security.distance'),
    unit: t('settings.security.distance_unit'),
    min: 50,
    max: 5000,
    help: t('settings.security.distance_help'),
  },
];

/** The file addresses are placed with. */
interface Geoip {
  database?: { kind: string; built_at: number; file?: string | null } | null;
  /** FINSTATS_GEOIP_DB names the file, so it is somebody else's to renew. */
  from_env?: boolean;
  folder?: string | null;
}

function SecuritySection() {
  const settings = useSettings();
  const tasks = useTasks();
  const download = tasks.task('geoip');
  useFinished(download, settings.reload); // another database is in use

  return (
    <SettingsCard
      view={settings}
      id="security"
      title={t('settings.sections.security.label')}
      sub={t('settings.security.card_sub')}
      bodyClass="fui-setting-row__rows"
    >
      {(now) => {
        const geoip: Geoip = now.geoip ?? {};
        return (
          <>
            <SettingRow id="geoip-database" label={t('settings.security.database')} help={whereFrom(geoip)}>
              <Database geoip={geoip} task={download} onStarted={tasks.refresh} />
            </SettingRow>
            {!geoip.from_env && (
              <SettingRow id="geoip-schedule" label={t('settings.security.up_to_date')} help={whenRenewed(download)}>
                <Button size="sm" href="/settings/tasks/geoip">
                  <Icon name="clock" size={13} />
                  {t('settings.security.schedule')}
                </Button>
              </SettingRow>
            )}
            {/* The rules decide which alerts are raised, so they are changed by whoever may read them. */}
            {can('see_network') && can('see_everyone') && (
              <NumberForm fields={TRAVEL_FIELDS} settings={now} onSave={settings.save} errorId="travel-err" />
            )}
          </>
        );
      }}
    </SettingsCard>
  );
}

function whereFrom({ from_env, folder }: Geoip): string {
  if (from_env) return t('settings.security.from_env');
  return folder ? t('settings.security.from_folder', { folder }) : t('settings.security.from_default_folder');
}

function whenRenewed(task: Task | undefined): string {
  if (!task?.triggers?.length) return t('settings.security.not_scheduled');
  return t('settings.security.scheduled', { triggers: task.triggers.map(triggerWords).join(', ') });
}

/** The database there is, and a button for the newest. */
function Database({ geoip, task, onStarted }: { geoip: Geoip; task?: Task; onStarted: () => Promise<void> }) {
  const { database, from_env } = geoip;
  const starting = useSave();
  const running = isRunning(task);
  const failed = task?.state === 'error' && (task.error || t('settings.security.download_failed'));

  async function start() {
    await api.post('/security/database');
    await onStarted();
  }
  function words() {
    if (running) return task?.message || t('settings.security.downloading');
    return database ? t('settings.security.download_newest') : t('settings.security.download');
  }

  return (
    <div className="home-known">
      {database ? (
        <p className="fui-field__help">
          {tNode('settings.security.built', {
            kind: <strong>{database.kind}</strong>,
            date: dateOnly(database.built_at),
          })}
          {database.file && (
            <>
              {' '}
              · <span className="mono">{database.file}</span>
            </>
          )}
        </p>
      ) : (
        <p className="fui-field__help">{t('settings.security.none_yet')}</p>
      )}
      <div className="form-actions">
        <Button
          size="sm"
          disabled={running || from_env}
          busy={starting.busy && t('settings.security.starting')}
          onClick={() => starting.run(start)}
        >
          <Icon name="upload" size={13} className="flip-v" />
          {words()}
        </Button>
      </div>
      <Problem id="geoip-err">{starting.error?.message || failed}</Problem>
    </div>
  );
}

export const security: SettingsSection = {
  key: 'security',
  label: t('settings.sections.security.label'),
  sub: t('settings.sections.security.sub'),
  group: t('settings.groups.tracking'),
  icon: 'shield',
  visible: () => can('manage'),
  entries: [
    { id: 'geoip-database', label: t('settings.security.database'), hint: t('settings.security.database_hint') },
    { id: 'geoip-schedule', label: t('settings.security.up_to_date'), hint: t('settings.security.up_to_date_hint') },
    ...TRAVEL_FIELDS.map(({ key, label }) => ({ id: key, label, hint: t('settings.security.travel_hint') })),
  ],
  Section: SecuritySection,
};
