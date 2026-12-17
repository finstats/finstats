// People by what they watched, in a table.

import { type Column, PlainTable } from '@/components/ui/data-table';
import { Avatar } from '@/components/media';
import { Duration, RelTime } from '@/components/time';
import { num } from '@/lib/format';
import { t } from '@/lib/i18n';
import type { Stamp } from '@/lib/types';

/** Somebody in a table: their picture and name, leading to their page. */
export function UserCell({ id, name }: { id: string; name: string }) {
  return (
    <a className="user-cell" href={`/users/${id}`}>
      <Avatar id={id} name={name} size={22} />
      <span>{name}</span>
    </a>
  );
}

/** Somebody who watched a title, or something with an actor in it. */
export interface Watcher {
  user_id: string;
  user_name: string;
  plays: number;
  watch_s: number;
  last_played_at: Stamp | null;
}

/** Who watched, how much, and when last. */
export function WatchersTable({ watchers }: { watchers: Watcher[] }) {
  return <PlainTable rows={watchers} rowKey={(watcher) => watcher.user_id} columns={WATCHER_COLUMNS} />;
}

const WATCHER_COLUMNS: Column<Watcher>[] = [
  {
    key: 'user',
    header: t('plays_table.user'),
    cell: (watcher) => <UserCell id={watcher.user_id} name={watcher.user_name} />,
  },
  {
    key: 'plays',
    header: t('pages.item.plays'),
    align: 'right',
    className: 'mono',
    cell: (watcher) => num(watcher.plays),
  },
  {
    key: 'watch',
    header: t('terms.watch_time'),
    align: 'right',
    cell: (watcher) => <Duration seconds={watcher.watch_s} />,
  },
  { key: 'last', header: t('pages.item.last_played'), cell: (watcher) => <RelTime at={watcher.last_played_at} /> },
];
