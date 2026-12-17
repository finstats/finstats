// Pipeline → Downloads: what is arriving right now, and under it what came in over time: the same data, after the fact.

import { useState } from 'react';
import { LibBucketList, SimpleColumns, SimpleColumnsTable } from '@/components/charts';
import { DownloadsList, loadDownloads, nothingDownloading } from '@/components/downloads';
import { Nothing } from '@/components/nothing';
import { Card, ChartCard } from '@/components/ui/card';
import { DataTable } from '@/components/ui/data-table';
import { EmptyState } from '@/components/ui/empty';
import { Segmented } from '@/components/ui/segmented';
import { SkeletonCard, SkeletonTiles } from '@/components/ui/skeleton';
import { StatTile, StatTiles } from '@/components/ui/stat-tile';
import { api } from '@/lib/api';
import { DataView, useData } from '@/lib/data';
import { bytes, dateTime, dayLabel, dayLabelLong, num, relTime } from '@/lib/format';
import { useFollow } from '@/lib/hooks';
import { t } from '@/lib/i18n';
import { store } from '@/lib/store';
import type { FileBucket, Stamp } from '@/lib/types';
import { tenth } from '@/pages/pipeline/figures';

export function DownloadsTab() {
  return (
    <>
      <Queue />
      <History />
    </>
  );
}

function Queue() {
  const view = useData((signal) => loadDownloads(signal));
  // A live list while this page is open, and only then: pushed when the queue is read again, or asked for every 5 s while
  // the live channel is not there.
  useFollow('downloads', { poll: view.reload, every: 5000, onData: view.show });

  return (
    <DataView view={view} skeleton={<SkeletonCard height={240} />}>
      {(downloads) => {
        if (nothingDownloading(downloads) && !downloads.problems?.length) {
          return (
            <EmptyState title={t('pages.pipeline.downloads_empty')}>
              {downloads.sources ? t('pages.pipeline.downloads_empty_sub') : t('pages.pipeline.downloads_empty_connect')}
            </EmptyState>
          );
        }
        return (
          <Card flush className="dl-card">
            <div className="dl-wrap"><DownloadsList downloads={downloads} /></div>
          </Card>
        );
      }}
    </DataView>
  );
}

// ---------------------------------------------------------------- what came in over time

interface Failure { at: Stamp; title?: string | null; source?: string | null; indexer?: string | null }
/** `/api/downloads/history`. */
interface HistoryReport {
  totals?: { imported?: number; failed?: number; grabbed?: number; size_bytes?: number };
  daily?: { day: string; size_bytes: number }[];
  indexers?: FileBucket[];
  quality?: FileBucket[];
  clients?: FileBucket[];
  failures?: Failure[];
}

const DAYS_KEY = 'finstats.grabDays';
const YEAR = 365;
const SPANS = [
  ...[7, 30, 90].map((value) => ({ value, label: t('pages.pipeline.days', { count: value }) })),
  { value: YEAR, label: t('pages.pipeline.a_year') },
];

/** The answer carries the span it is of: while another is on its way, what is on screen is still the one before. */
async function loadHistory(days: number, signal: AbortSignal) {
  const report: HistoryReport = await api.get('/downloads/history', { days }, { signal });
  return { ...report, days };
}

function History() {
  const [days, setDays] = useState(() => Number(store.get(DAYS_KEY)) || 30);
  const view = useData((signal) => loadHistory(days, signal), [days]);

  function look(back: number) {
    store.set(DAYS_KEY, String(back));
    setDays(back);
  }

  return (
    <section className="dl-history">
      <div className="filters">
        <h2 className="section-title">{t('pages.pipeline.history.title')}</h2>
        <Segmented size="sm" label={t('pages.pipeline.history.how_far_back')} value={days} options={SPANS} onChange={look} />
      </div>
      <DataView view={view} className="stack" skeleton={<><SkeletonTiles count={3} /><SkeletonCard height={227} /></>}>
        {({ totals = {}, daily, indexers, quality, clients, failures, days }) => {
          if (!totals.imported && !totals.failed && !totals.grabbed) return null;
          return (
            <>
              <Totals totals={totals} days={days} />
              <PerDay daily={daily ?? []} />
              <div className="grid-3">
                <Card title={t('pages.pipeline.history.indexers')} sub={t('pages.pipeline.history.indexers_sub')}>
                  <LibBucketList buckets={indexers} />
                </Card>
                <Card title={t('pages.pipeline.history.quality')} sub={t('pages.pipeline.history.quality_sub')}>
                  <LibBucketList buckets={quality} />
                </Card>
                <Card title={t('pages.pipeline.history.clients')} sub={t('pages.pipeline.history.clients_sub')}>
                  <LibBucketList buckets={clients} />
                </Card>
              </div>
              <Failures failures={failures ?? []} />
            </>
          );
        }}
      </DataView>
    </section>
  );
}

function Totals({ totals, days }: { totals: NonNullable<HistoryReport['totals']>; days: number }) {
  const { imported = 0, failed, grabbed, size_bytes: size = 0 } = totals;
  return (
    <StatTiles>
      <StatTile
        label={t('pages.pipeline.history.arrived')}
        value={num(imported)}
        hint={days === YEAR
          ? t('pages.pipeline.history.in_the_last_year')
          : t('pages.pipeline.history.in_the_last_days', { count: days })}
      />
      <StatTile
        label={t('pages.pipeline.history.downloaded')}
        value={bytes(size)}
        hint={imported > 0 && t('pages.pipeline.history.on_average', { size: bytes(size / imported) })}
      />
      <StatTile
        label={t('pages.pipeline.history.failed')}
        value={num(failed)}
        hint={!!grabbed && t('pages.pipeline.history.of_grabbed', { grabbed })}
      />
    </StatTiles>
  );
}

function PerDay({ daily }: { daily: NonNullable<HistoryReport['daily']> }) {
  const days = daily.map(({ day, size_bytes }) => ({
    label: dayLabel(day),
    title: dayLabelLong(day),
    value: Math.round((size_bytes / 1e9) * 10) / 10,
  }));
  return (
    <ChartCard
      title={t('pages.pipeline.history.per_day_title')}
      sub={t('pages.pipeline.history.per_day_sub')}
      chart={
        <SimpleColumns
          rows={days}
          unit={(count) => t('pages.pipeline.history.gb', { count })}
          ariaLabel={t('pages.pipeline.history.per_day_aria')}
        />
      }
      table={<SimpleColumnsTable rows={days} head={[t('pages.pipeline.history.day'), 'GB']} write={tenth} />}
    />
  );
}

function Failures({ failures }: { failures: Failure[] }) {
  if (!failures.length) return null;
  return (
    <Card flush title={t('pages.pipeline.history.failures_title')} sub={t('pages.pipeline.history.failures_sub')}>
      <DataTable
        rows={failures}
        rowKey={(failure, i) => `${failure.at}/${failure.source ?? i}`}
        columns={[
          {
            key: 'when',
            header: t('pages.pipeline.history.when'),
            className: 'mono nowrap',
            value: (failure) => failure.at,
            cellProps: (failure) => ({ title: dateTime(failure.at) }),
            cell: (failure) => relTime(failure.at),
          },
          {
            key: 'title',
            header: t('pages.pipeline.col.title'),
            cell: (failure) => (
              <span className="dl-release mono">{failure.source || failure.title || t('common.unknown')}</span>
            ),
          },
          { key: 'indexer', header: t('pages.pipeline.history.indexer'), cell: (failure) => failure.indexer || <Nothing /> },
        ]}
      />
    </Card>
  );
}
