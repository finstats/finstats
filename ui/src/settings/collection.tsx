// Settings → Collection: how closely plays are followed, and what counts as one.

import { Button } from '@/components/ui/button';
import { Icon } from '@/components/ui/icon';
import { SettingRow } from '@/components/ui/setting-row';
import { t } from '@/lib/i18n';
import { can, isAdmin } from '@/lib/state';
import { type NumberField, NumberForm, SettingsCard, type SettingsSection, useSettings } from './common';

const seconds = t('settings.collection.seconds');
const FIELDS: NumberField[] = [
  {
    key: 'active_interval_s',
    label: t('settings.collection.active.label'),
    unit: seconds,
    min: 1,
    max: 60,
    help: t('settings.collection.active.help'),
  },
  {
    key: 'idle_interval_s',
    label: t('settings.collection.idle.label'),
    unit: seconds,
    min: 1,
    max: 60,
    help: t('settings.collection.idle.help'),
  },
  {
    key: 'merge_window_s',
    label: t('settings.collection.merge.label'),
    unit: seconds,
    min: 0,
    max: 3600,
    help: t('settings.collection.merge.help'),
  },
  {
    key: 'group_window_s',
    label: t('settings.collection.group.label'),
    unit: seconds,
    min: 5,
    max: 600,
    help: t('settings.collection.group.help'),
  },
  {
    key: 'min_play_s',
    label: t('settings.collection.min_play.label'),
    unit: seconds,
    min: 0,
    max: 3600,
    help: t('settings.collection.min_play.help'),
  },
];

function CollectionSection() {
  const settings = useSettings();
  // The merge window rewrites how history is kept, for good: an administrator's to change.
  const fields = FIELDS.filter((field) => field.key !== 'merge_window_s' || isAdmin());

  return (
    <SettingsCard
      view={settings}
      id="collection"
      title={t('settings.sections.collection.label')}
      sub={t('settings.collection.card_sub')}
      bodyClass="fui-setting-row__rows"
    >
      {(now) => (
        <>
          <SettingRow
            id="library-read"
            label={t('settings.collection.library_read')}
            help={t('settings.collection.library_read_help')}
          >
            <Button size="sm" href="/settings/tasks/sync_libraries">
              <Icon name="clock" size={13} />
              {t('settings.collection.schedule')}
            </Button>
          </SettingRow>
          <NumberForm fields={fields} settings={now} onSave={settings.save} errorId="collect-err" />
        </>
      )}
    </SettingsCard>
  );
}

export const collection: SettingsSection = {
  key: 'collection',
  label: t('settings.sections.collection.label'),
  sub: t('settings.sections.collection.sub'),
  group: t('settings.groups.tracking'),
  icon: 'activity',
  visible: () => can('manage'),
  entries: FIELDS.map(({ key, label }) => ({
    id: key,
    label,
    hint: `${key.replace(/_/g, ' ')} ${t('settings.collection.field_hint')}`,
  })),
  Section: CollectionSection,
};
