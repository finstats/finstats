// Server → Devices: every device that has signed in to Jellyfin, and who used it last.

import { useState } from 'react';
import { Nothing } from '@/components/nothing';
import { RelTime } from '@/components/time';
import { SearchField } from '@/components/search-field';
import { Card } from '@/components/ui/card';
import { PlainTable } from '@/components/ui/data-table';
import { EmptyState } from '@/components/ui/empty';
import { SkeletonCard } from '@/components/ui/skeleton';
import { num } from '@/lib/format';
import { t } from '@/lib/i18n';
import type { SectionProps } from '@/pages/server';
import { type Device, ServerView } from '@/pages/server/details';

export function DevicesSection({ server }: SectionProps) {
  return (
    <ServerView server={server} skeleton={<SkeletonCard rows={5} />}>
      {({ devices }) => <DevicesCard devices={devices ?? []} />}
    </ServerView>
  );
}

/** A handful is read faster than it is searched. */
const WORTH_SEARCHING = 5;

function matches({ name, app, app_version, last_user_name }: Device, words: string): boolean {
  return [name, app, app_version, last_user_name].some((value) => value?.toLowerCase().includes(words));
}

function DevicesCard({ devices }: { devices: Device[] }) {
  const [search, setSearch] = useState('');
  const shown = search ? devices.filter((device) => matches(device, search.toLowerCase())) : devices;
  const count = search ? t('pages.server.devices.shown_of', { shown: shown.length, total: devices.length }) : num(devices.length);

  return (
    <Card
      flush
      id="devices"
      title={<>{t('pages.server.devices.title')} <span className="mono muted">{count}</span></>}
      sub={t('pages.server.devices.sub')}
      actions={devices.length > WORTH_SEARCHING && (
        <SearchField
          small
          onSearch={setSearch}
          label={t('pages.server.devices.filter_aria')}
          placeholder={t('pages.server.devices.filter_placeholder')}
          spellCheck={false}
        />
      )}
    >
      <div>
        <PlainTable
          rows={shown}
          rowKey={(device, i) => device.device_id ?? i}
          empty={devices.length
            ? <EmptyState title={t('pages.server.devices.no_match')}>{t('pages.server.devices.no_match_sub')}</EmptyState>
            : <EmptyState title={t('pages.server.devices.none')} />}
          columns={[
            {
              key: 'device',
              header: t('pages.server.devices.device'),
              className: 'wrap-cell',
              cell: (device) => device.name || t('pages.server.devices.unknown_device'),
            },
            {
              key: 'app',
              header: t('pages.server.devices.app'),
              cell: (device) => (
                <div className="client-cell">
                  <span>{device.app || '–'}</span>
                  <span className="muted mono">{device.app_version}</span>
                </div>
              ),
            },
            { key: 'user', header: t('pages.server.devices.last_user'), cell: (device) => <LastUser device={device} /> },
            {
              key: 'seen',
              header: t('pages.server.devices.last_seen'),
              cell: (device) => (device.last_seen ? <RelTime at={device.last_seen} /> : <Nothing />),
            },
          ]}
        />
      </div>
    </Card>
  );
}

function LastUser({ device: { last_user_id: id, last_user_name: name } }: { device: Device }) {
  if (id) return <a href={`/users/${id}`}>{name || t('pages.server.devices.unknown_user')}</a>;
  return name ? <>{name}</> : <Nothing />;
}
