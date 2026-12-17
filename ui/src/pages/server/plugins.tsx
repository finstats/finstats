// Server → Plugins: what is installed in Jellyfin, and whether it runs.

import { Status } from '@/components/ui/badge';
import { Card } from '@/components/ui/card';
import { PlainTable } from '@/components/ui/data-table';
import { EmptyState } from '@/components/ui/empty';
import { SkeletonCard } from '@/components/ui/skeleton';
import { t } from '@/lib/i18n';
import type { SectionProps } from '@/pages/server';
import { type Plugin, ServerView } from '@/pages/server/details';

/** Jellyfin's PluginStatus values. */
const STATUSES = ['Active', 'Restart', 'Deleted', 'Superceded', 'Malfunctioned', 'NotSupported', 'Disabled'];

export function PluginsSection({ server }: SectionProps) {
  return (
    <ServerView server={server} skeleton={<SkeletonCard rows={5} />}>
      {({ plugins }) => (
        <Card flush id="plugins" title={t('pages.server.plugins.title')}>
          <PlainTable
            rows={plugins ?? []}
            rowKey={(plugin, i) => plugin.name ?? i}
            empty={<EmptyState title={t('pages.server.plugins.none')} />}
            columns={[
              {
                key: 'plugin',
                header: t('pages.server.plugins.plugin'),
                cellProps: (plugin) => ({ title: plugin.description || undefined }),
                cell: (plugin) => plugin.name || '–',
              },
              {
                key: 'version',
                header: t('pages.server.plugins.version'),
                className: 'mono',
                cell: (plugin) => plugin.version || '–',
              },
              { key: 'status', header: t('pages.server.plugins.status'), cell: (plugin) => <PluginStatus plugin={plugin} /> },
            ]}
          />
        </Card>
      )}
    </ServerView>
  );
}

function PluginStatus({ plugin }: { plugin: Plugin }) {
  const status = plugin.status || 'Active';
  return (
    <Status tone={status === 'Active' ? 'good' : 'warning'}>
      {STATUSES.includes(status) ? t(`pages.server.plugins.state.${status}`) : status}
    </Status>
  );
}
