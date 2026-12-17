// Settings → Connections and Notifications: the services around Jellyfin, and where what FinStats finds is sent.

import { Card } from '@/components/ui/card';
import { ConnectionsPanel } from '@/components/connections';
import { mayNotify, NotificationsPanel } from '@/components/notifications';
import { t } from '@/lib/i18n';
import { isAdmin } from '@/lib/state';
import type { SettingsSection } from './common';

export const connections: SettingsSection = {
  key: 'connections',
  label: t('settings.sections.connections.label'),
  sub: t('settings.sections.connections.sub'),
  group: t('settings.groups.services'),
  icon: 'plug',
  visible: () => isAdmin(),
  entries: [
    { id: 'connections', label: t('settings.sections.connections.sub'), hint: t('settings.services.connections_hint') },
  ],
  Section: () => (
    <Card
      id="connections"
      title={t('settings.sections.connections.label')}
      sub={t('settings.services.connections_sub')}
    >
      <ConnectionsPanel />
    </Card>
  ),
};

export const notifications: SettingsSection = {
  key: 'notifications',
  label: t('settings.sections.notifications.label'),
  sub: t('settings.sections.notifications.sub'),
  group: t('settings.groups.services'),
  icon: 'inbox',
  visible: () => mayNotify(),
  entries: [
    { id: 'notifications', label: t('settings.services.destinations'), hint: t('settings.services.destinations_hint') },
    { id: 'notify-public-url', label: t('settings.services.public_url'), hint: t('settings.services.public_url_hint') },
  ],
  Section: () => (
    <Card
      id="notifications"
      title={t('settings.sections.notifications.label')}
      sub={t('settings.services.notifications_sub')}
    >
      <NotificationsPanel />
    </Card>
  ),
};
