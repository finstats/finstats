import { EmptyChart } from '@/components/ui/empty';
import { RankList } from '@/components/ui/rank-list';
import { Avatar, Poster } from '@/components/media';
import { Duration } from '@/components/time';
import { t } from '@/lib/i18n';
import type { TopRow } from '@/lib/types';

const PAGES = { items: '/items', users: '/users', libraries: '/libraries' };

export interface TopListProps {
  rows: TopRow[] | null | undefined;
  /** What the rows are: titles with their posters, people with their pictures, or libraries. */
  kind?: keyof typeof PAGES;
  empty?: string;
}

/** What was watched the most, in order. */
export function TopList({ rows, kind = 'items', empty = t('plays_table.empty_range') }: TopListProps) {
  if (!rows?.length) return <EmptyChart small>{empty}</EmptyChart>;
  return (
    <RankList
      rows={rows.map((row) => ({
        href: row.id ? `${PAGES[kind]}/${row.id}` : null,
        thumb: <Thumb row={row} kind={kind} />,
        name: row.name,
        sub: [row.sub, row.users != null && t('terms.user', { count: row.users })].filter(Boolean).join(' · '),
        value: <Duration seconds={row.watch_s} className="mono fui-rank-list__watch" />,
        note: t('terms.play', { count: row.plays || 0 }),
      }))}
    />
  );
}

function Thumb({ row, kind }: { row: TopRow; kind: keyof typeof PAGES }) {
  if (kind === 'users') return <Avatar id={row.id} name={row.name} size={36} />;
  if (kind === 'items') return <Poster id={row.image_item_id} name={row.name} size="sm" />;
  return null;
}
