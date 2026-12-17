// Plays in a table: the activity page, a title's, a person's, the dashboard's latest. A press on a row opens the play.

import { Badge } from '@/components/ui/badge';
import { type Column, DataTable, type ServerSort } from '@/components/ui/data-table';
import { EmptyState } from '@/components/ui/empty';
import { Icon } from '@/components/ui/icon';
import { Meter } from '@/components/ui/meter';
import { Avatar, PlayTitle, Poster } from '@/components/media';
import { Duration, RelTime } from '@/components/time';
import { cn } from '@/finui/cn';
import { clock, methodLabel, pct, shortStamp } from '@/lib/format';
import { t } from '@/lib/i18n';
import { can } from '@/lib/state';
import type { Play } from '@/lib/types';

const METHOD_CLASS: Record<string, string> = { DirectPlay: 'm-direct', DirectStream: 'm-stream', Transcode: 'm-transcode' };

/** How a play reached its player: direct play, direct stream or transcode. */
export function MethodBadge({ method }: { method: string | null | undefined }) {
  return <Badge dot className={cn('method', METHOD_CLASS[method ?? ''])}>{methodLabel(method)}</Badge>;
}

/** How much of a title was watched, and where in it playback stopped. Imported plays never recorded the place. */
export function Completion({ play }: { play: Pick<Play, 'completion' | 'position_s' | 'runtime_s'> }) {
  if (play.completion == null) return <span className="muted mono">–</span>;
  const share = Math.max(0, Math.min(1, play.completion));
  const stoppedAt = play.position_s != null && play.runtime_s ? `${clock(play.position_s)} / ${clock(play.runtime_s)}` : null;
  return (
    <span className="completion-cell">
      <span className="completion" title={t('plays_table.stopped_at', { position: stoppedAt || pct(share) })}>
        <Meter value={share} role="img" aria-label={t('components.pct_watched', { pct: pct(share) })} />
        <span className="mono">{pct(share)}</span>
      </span>
      {stoppedAt && <span className="cell-sub mono">{stoppedAt}</span>}
    </span>
  );
}

export interface PlaysTableProps {
  plays: Play[] | null | undefined;
  /** A column with who watched, where the list is of more than one person. */
  showUser?: boolean;
  /** A press on a row, by mouse or keyboard. */
  onOpen?: (play: Play) => void;
  /** What an empty list says. */
  empty?: string;
  /** For a list the server pages and sorts; without it the rows on screen are sorted here. */
  sort?: ServerSort | null;
}

export function PlaysTable({ plays, showUser = true, onOpen, empty = t('plays_table.empty'), sort }: PlaysTableProps) {
  if (!plays?.length) return <EmptyState title={empty} />;
  return (
    <DataTable
      className="plays"
      hover
      filter={false}
      rows={plays}
      rowKey={(play) => play.id}
      columns={[showUser && USER, TITLE, WHEN, WATCHED, PROGRESS, CLIENT, METHOD, can('see_network') && ADDRESS]}
      server={sort ?? undefined}
      onRowClick={onOpen}
      rowProps={(play) => ({
        className: play.active ? 'is-live' : undefined,
        'aria-label': t('plays_table.open_details', { title: play.item_name || t('components.a_play') }),
      })}
    />
  );
}

// ---------------------------------------------------------------- the columns
// `sort` is the way a first press sorts: the same whether the server does it or this table.

const USER: Column<Play> = {
  key: 'user',
  header: t('plays_table.user'),
  sort: 'asc',
  cell: (play) => (
    <a className="user-cell" href={`/users/${play.user_id}`}>
      <Avatar id={play.user_id} name={play.user_name} size={22} />
      <span>{play.user_name}</span>
    </a>
  ),
};

const TITLE: Column<Play> = {
  key: 'title',
  header: t('plays_table.title'),
  sort: 'asc',
  className: 'td-title',
  cell: (play) => (
    <div className="title-cell">
      <Poster id={play.image_item_id} name={play.series_name || play.item_name} size="xs" />
      <PlayTitle play={play} />
      {(play.group_size ?? 0) > 1 && <TogetherMark count={play.group_size!} />}
    </div>
  ),
};

const WHEN: Column<Play> = {
  key: 'when',
  header: t('plays_table.when'),
  sort: 'desc',
  // One still going on is the latest there is.
  cellProps: (play) => ({ 'data-sort': play.active ? Date.now() : undefined }),
  cell: (play) => {
    if (play.active) return <Badge live>{t('plays_table.playing_now')}</Badge>;
    const at = play.ended_at || play.started_at;
    return (
      <span className="when-cell">
        <RelTime at={at} />
        <span className="cell-sub mono">{shortStamp(at)}</span>
      </span>
    );
  },
};

const WATCHED: Column<Play> = {
  key: 'watched',
  header: t('plays_table.watched'),
  sort: 'desc',
  align: 'right',
  cell: (play) => <Duration seconds={play.duration_s} />,
};

const PROGRESS: Column<Play> = {
  key: 'progress',
  header: t('plays_table.progress'),
  sort: 'desc',
  cell: (play) => <Completion play={play} />,
};

const CLIENT: Column<Play> = {
  key: 'client',
  header: t('plays_table.client'),
  sort: 'asc',
  cell: (play) => (
    <div className="client-cell">
      <span>{play.client || '–'}</span>
      <span className="muted">{play.device_name}</span>
    </div>
  ),
};

const METHOD: Column<Play> = {
  key: 'method',
  header: t('plays_table.method'),
  sort: 'asc',
  cell: (play) => <MethodBadge method={play.play_method} />,
};

const ADDRESS: Column<Play> = {
  key: 'ip',
  header: t('plays_table.ip_address'),
  sort: 'asc',
  className: 'mono',
  cell: (play) => {
    if (!play.remote_ip) return '–';
    return (
      <span className="ip-cell">
        {play.remote_ip}
        {play.is_local != null && <NetworkMark isLocal={play.is_local} />}
      </span>
    );
  },
};

function TogetherMark({ count }: { count: number }) {
  return (
    <span
      className="group-mark"
      role="img"
      title={t('plays_table.together_title', { count })}
      aria-label={t('components.together_aria', { count })}
    >
      <Icon name="together" size={13} />
    </span>
  );
}

function NetworkMark({ isLocal }: { isLocal: boolean }) {
  const words = isLocal ? t('plays_table.local') : t('plays_table.remote');
  return (
    <span className="ip-net" role="img" title={words} aria-label={words}>
      <Icon name={isLocal ? 'lan' : 'globe'} size={12} />
    </span>
  );
}
