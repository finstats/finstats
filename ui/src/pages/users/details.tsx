// The smaller parts of a profile: what Jellyfin itself knows of somebody, their devices, and where they watch from.

import { Chip } from '@/components/ui/chip';
import { PlainTable } from '@/components/ui/data-table';
import { EmptyState } from '@/components/ui/empty';
import { RelTime } from '@/components/time';
import { num } from '@/lib/format';
import { t } from '@/lib/i18n';
import type { Stamp } from '@/lib/types';

export interface JellyfinFlags { played_movies?: number; played_episodes?: number; favorites?: number }

/** Jellyfin's own flags: they cover what was watched before FinStats was installed. */
export function JellyfinStrip({ flags }: { flags: JellyfinFlags | null | undefined }) {
  if (!flags) return null;
  const facts = [
    { label: t('pages.users.movies_played'), count: flags.played_movies },
    { label: t('pages.users.episodes_played'), count: flags.played_episodes },
    { label: t('pages.users.favourites'), count: flags.favorites },
  ];
  return (
    <section className="strip" aria-label={t('pages.users.in_jellyfin')}>
      <h2 className="strip-title">{t('pages.users.in_jellyfin')}</h2>
      <dl className="strip-facts">
        {facts.map(({ label, count }) => (
          <div key={label}>
            <dt>{label}</dt>
            <dd className="mono">{num(count)}</dd>
          </div>
        ))}
      </dl>
      <p className="strip-note">{t('pages.users.jellyfin_note')}</p>
    </section>
  );
}

export interface UserDevice {
  device_id?: string | null;
  device_name?: string | null;
  client?: string | null;
  app_version?: string | null;
  plays: number;
  last_seen?: Stamp | null;
}

export function DevicesTable({ devices }: { devices: UserDevice[] | undefined }) {
  return (
    <PlainTable
      rows={devices ?? []}
      rowKey={(device, i) => device.device_id ?? i}
      empty={<EmptyState title={t('pages.users.no_devices')} />}
      columns={[
        { key: 'device', header: t('pages.users.device'), cell: (device) => device.device_name || '–' },
        { key: 'client', header: t('plays_table.client'), cell: (device) => device.client || '–' },
        {
          key: 'version',
          header: t('pages.users.version'),
          className: 'mono',
          cell: (device) => device.app_version || '–',
        },
        {
          key: 'plays',
          header: t('pages.users.plays'),
          align: 'right',
          className: 'mono',
          cell: (device) => num(device.plays),
        },
        { key: 'last_used', header: t('pages.users.last_used'), cell: (device) => <RelTime at={device.last_seen} /> },
      ]}
    />
  );
}

export interface UserAddress {
  ip: string;
  is_local?: boolean;
  plays: number;
  first_seen?: Stamp | null;
  last_seen?: Stamp | null;
}

export function AddressesTable({ addresses }: { addresses: UserAddress[] | undefined }) {
  return (
    <PlainTable
      rows={addresses ?? []}
      rowKey={(address) => address.ip}
      empty={<EmptyState title={t('pages.users.no_ips')} />}
      columns={[
        { key: 'ip', header: t('plays_table.ip_address'), className: 'mono', cell: (address) => address.ip },
        {
          key: 'network',
          header: t('pages.users.network'),
          cell: (address) => <Chip>{address.is_local ? t('pages.users.local') : t('pages.users.remote')}</Chip>,
        },
        {
          key: 'plays',
          header: t('pages.users.plays'),
          align: 'right',
          className: 'mono',
          cell: (address) => num(address.plays),
        },
        {
          key: 'first_seen',
          header: t('pages.users.first_seen'),
          cell: (address) => <RelTime at={address.first_seen} />,
        },
        {
          key: 'last_seen',
          header: t('pages.users.last_seen_head'),
          cell: (address) => <RelTime at={address.last_seen} />,
        },
      ]}
    />
  );
}
