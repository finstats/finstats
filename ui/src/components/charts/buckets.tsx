// A ranked list of named things with a bar each. It is a table itself, so it has no twin.

import { type Column, SortableTable } from '@/components/ui/data-table';
import { EmptyChart } from '@/components/ui/empty';
import { bytes, duration, durationExact, num } from '@/lib/format';
import { t } from '@/lib/i18n';
import type { Bucket, FileBucket } from '@/lib/types';
import { SINGLE } from './series';

interface Naming {
  /** A name as a person reads it, from the one the server gives. */
  labelFn?: (name: string) => string | null | undefined;
  empty?: string;
}

export interface BucketListProps extends Naming {
  buckets: Bucket[] | null | undefined;
  /** `false` leaves the watch time out. */
  watch?: boolean;
}

/** Names by how often they were played: genres, clients, networks. */
export function BucketList({ buckets, labelFn, empty = t('charts.nothing_recorded'), watch = true }: BucketListProps) {
  const rows = buckets ?? [];
  if (!rows.some((bucket) => (bucket.plays || 0) > 0 || (bucket.watch_s || 0) > 0)) return <EmptyChart small>{empty}</EmptyChart>;
  return (
    <Bars
      rows={rows}
      labelFn={labelFn}
      countHead={t('charts.plays')}
      count={(bucket) => bucket.plays || 0}
      last={watch && {
        key: 'watch',
        header: t('terms.watch_time'),
        align: 'right',
        className: 'mono bucket-watch',
        cellProps: (bucket) => ({ title: durationExact(bucket.watch_s) }),
        cell: (bucket) => duration(bucket.watch_s),
      }}
    />
  );
}

export interface LibBucketListProps extends Naming {
  buckets: (FileBucket | null)[] | null | undefined;
  /** What is counted; files unless told otherwise. */
  unit?: string;
}

/** What the library is made of: files of each sort, and how much they take on disk. */
export function LibBucketList({ buckets, labelFn, empty = t('charts.nothing_yet'), unit = t('charts.files') }: LibBucketListProps) {
  const rows = (buckets ?? []).filter((bucket) => bucket?.name != null) as FileBucket[];
  if (!rows.length) return <EmptyChart small>{empty}</EmptyChart>;
  return (
    <Bars
      rows={rows}
      labelFn={labelFn}
      countHead={unit}
      count={(bucket) => bucket.count || 0}
      last={rows.some((bucket) => (bucket.size_bytes || 0) > 0) && {
        key: 'size',
        header: t('charts.size'),
        align: 'right',
        className: 'mono bucket-watch',
        cell: (bucket) => (bucket.size_bytes ? bytes(bucket.size_bytes) : '–'),
      }}
    />
  );
}

interface BarsProps<Row> {
  rows: Row[];
  labelFn?: Naming['labelFn'];
  countHead: string;
  count: (row: Row) => number;
  last: Column<Row> | false;
}

/** A bar too short to see still shows that there is something. */
const widthOf = (share: number) => `${Math.max(1.5, share * 100)}%`;

/** One colour for every bar: the names are in no order of their own. */
function Bars<Row extends { name: string }>({ rows, labelFn = (name) => name, countHead, count, last }: BarsProps<Row>) {
  const max = Math.max(1, ...rows.map(count));
  return (
    <SortableTable
      unstyled
      className="buckets"
      rows={rows}
      rowKey={(row) => String(row.name)}
      columns={[
        {
          key: 'name',
          header: t('charts.name'),
          rowHeader: true,
          className: 'bucket-name',
          cellProps: (row) => ({ title: labelFn(row.name) ?? undefined }),
          cell: (row) => labelFn(row.name),
        },
        {
          key: 'share',
          header: <span className="sr-only">{t('charts.share')}</span>,
          sort: false,
          className: 'bucket-bar',
          cell: (row) => (
            <span className="bucket-track">
              {count(row) > 0 && <span className="bucket-fill" style={{ width: widthOf(count(row) / max), background: SINGLE }} />}
            </span>
          ),
        },
        { key: 'count', header: countHead, align: 'right', className: 'mono bucket-plays', cell: (row) => num(count(row)) },
        last,
      ]}
    />
  );
}
