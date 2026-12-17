// /playback: how plays reached their players. Direct or transcoded and why, the files behind them, how many at once, and
// the files that gave people trouble.

import { useState } from 'react';
import { Card, ChartCard } from '@/components/ui/card';
import { ChartTable } from '@/components/ui/data-table';
import { PageHeader } from '@/components/ui/page-header';
import { Segmented } from '@/components/ui/segmented';
import { SkeletonCard } from '@/components/ui/skeleton';
import { BucketList, type BucketListProps, MethodsBar } from '@/components/charts';
import { transcodeReason } from '@/components/cards';
import { FilterBar } from '@/components/filters';
import { api, soft } from '@/lib/api';
import { DataView, useData } from '@/lib/data';
import { duration, methodLabel, num, pct } from '@/lib/format';
import { useTitle } from '@/lib/hooks';
import { t } from '@/lib/i18n';
import { during } from '@/lib/period';
import { usePresetsAhead } from '@/lib/presets-ahead';
import type { PageProps, Prefetch } from '@/lib/router';
import { type Scope, scopeOf, useScope } from '@/lib/scope';
import { store } from '@/lib/store';
import type { Bucket } from '@/lib/types';
import { FileCards } from './playback/files';
import { InsightCards } from './playback/insights';

/** `/api/stats/playback`: the same plays, counted by one thing after another. */
type Counted = Partial<Record<
  | 'methods' | 'transcode_reasons' | 'hw_accel' | 'clients' | 'video_codecs' | 'resolutions' | 'video_ranges'
  | 'audio_codecs' | 'audio_channels' | 'containers' | 'subtitles' | 'original_audio',
  Bucket[]
>>;

async function loadPlayback({ period, userId }: Scope, signal: AbortSignal) {
  const get = (path: string) => api.get(path, { ...during(period), user_id: userId }, { signal });
  const [counted, insights, files] = await Promise.all([
    get('/stats/playback') as Promise<Counted>,
    soft(get('/stats/insights')),
    soft(get('/stats/files')),
  ]);
  return { counted, insights, files };
}

export const prefetchPlayback: Prefetch = ({ query, signal }) => [() => loadPlayback(scopeOf(query), signal)];

export function PlaybackPage({ query }: PageProps) {
  useTitle(t('nav.playback'));
  const scope = useScope(query);
  const view = useData((signal) => loadPlayback(scope, signal), [scope.period, scope.userId]);
  usePresetsAhead(
    { settled: !!view.data, shown: scope.period, of: scope.userId },
    (days, signal) => loadPlayback({ ...scope, period: days }, signal),
  );

  return (
    <>
      <PageHeader title={t('nav.playback')} sub={t('pages.playback.sub')} />
      <FilterBar {...scope} />
      <DataView view={view} className="stack" skeleton={<PlaybackSkeleton />}>
        {({ counted, insights, files }) => (
          <>
            <MethodsCard methods={counted.methods} />
            <InsightCards insights={insights} />
            <FileCards files={files} />
            <CountedCards counted={counted} />
          </>
        )}
      </DataView>
    </>
  );
}

const METRIC_KEY = 'finstats.methodMetric';
type Metric = 'plays' | 'watch_s';

/** Direct play, direct stream and transcode, by plays or by watch time; which one is remembered. */
function MethodsCard({ methods = [] }: { methods: Bucket[] | undefined }) {
  const [metric, setMetric] = useState<Metric>(() => (store.get(METRIC_KEY) === 'watch_s' ? 'watch_s' : 'plays'));
  const measure = (value: Metric) => {
    setMetric(value);
    store.set(METRIC_KEY, value);
  };
  const choice = (
    <Segmented
      size="sm"
      label={t('pages.playback.measure')}
      value={metric}
      options={[
        { value: 'plays', label: t('pages.playback.plays') },
        { value: 'watch_s', label: t('terms.watch_time') },
      ]}
      onChange={measure}
    />
  );
  return (
    <ChartCard
      title={t('pages.playback.methods_title')}
      sub={t('pages.playback.methods_sub')}
      controls={choice}
      chart={<MethodsBar methods={methods} metric={metric} />}
      table={<MethodsTable methods={methods} />}
    />
  );
}

function MethodsTable({ methods }: { methods: Bucket[] }) {
  const total = methods.reduce((sum, method) => sum + (method.plays || 0), 0);
  return (
    <ChartTable
      rows={methods}
      rowKey={(method) => method.name}
      columns={[
        { key: 'method', header: t('plays_table.method'), cell: (method) => methodLabel(method.name) },
        {
          key: 'plays',
          header: t('pages.playback.plays'),
          align: 'right',
          className: 'mono',
          cell: (method) => num(method.plays),
        },
        {
          key: 'share',
          header: t('pages.playback.share'),
          align: 'right',
          className: 'mono',
          cell: (method) => (total ? pct((method.plays || 0) / total, 1) : '–'),
        },
        {
          key: 'watch',
          header: t('terms.watch_time'),
          align: 'right',
          className: 'mono',
          cell: (method) => duration(method.watch_s),
        },
      ]}
    />
  );
}

// ---------------------------------------------------------------- plays by one thing after another

function CountedCards({ counted }: { counted: Counted }) {
  const files = t('pages.playback.source_files');
  const audio = t('pages.playback.selected_audio');
  const nothingTranscoded = t('pages.playback.nothing_transcoded');
  return (
    <>
      <div className="grid-3">
        <CountedCard
          title={t('pages.playback.reasons_title')}
          sub={t('pages.playback.reasons_sub')}
          buckets={counted.transcode_reasons}
          labelFn={transcodeReason}
          empty={nothingTranscoded}
        />
        <CountedCard
          title={t('pages.playback.hw_title')}
          sub={t('pages.playback.hw_sub')}
          buckets={counted.hw_accel}
          labelFn={accelerator}
          empty={nothingTranscoded}
        />
        <CountedCard
          title={t('pages.playback.clients_title')}
          sub={t('pages.playback.clients_sub')}
          buckets={counted.clients}
        />
      </div>
      <div className="grid-3">
        <CountedCard
          title={t('pages.playback.video_codecs')}
          sub={files}
          buckets={counted.video_codecs}
          labelFn={codec}
        />
        <CountedCard title={t('pages.playback.resolutions')} sub={files} buckets={counted.resolutions} />
        <CountedCard title={t('pages.playback.dynamic_range')} sub={files} buckets={counted.video_ranges} />
      </div>
      <div className="grid-3">
        <CountedCard
          title={t('pages.playback.audio_codecs')}
          sub={audio}
          buckets={counted.audio_codecs}
          labelFn={codec}
        />
        <CountedCard
          title={t('pages.playback.audio_channels')}
          sub={audio}
          buckets={counted.audio_channels}
          labelFn={channels}
        />
        <CountedCard title={t('pages.playback.containers')} sub={files} buckets={counted.containers} labelFn={codec} />
      </div>
      <div className="grid-3">
        <CountedCard
          title={t('pages.playback.subtitles')}
          sub={t('pages.playback.selected_subtitle')}
          buckets={counted.subtitles}
          labelFn={(name) => (name === 'None' ? t('pages.playback.off') : name)}
        />
        {/* Only a server that names the language a title was made in (Jellyfin 12) has anything to compare. */}
        {!!counted.original_audio?.length && (
          <CountedCard
            title={t('pages.playback.original_title')}
            sub={t('pages.playback.original_sub')}
            buckets={counted.original_audio}
            labelFn={originality}
          />
        )}
      </div>
    </>
  );
}

function CountedCard({ title, sub, ...list }: { title: string; sub: string } & BucketListProps) {
  return <Card title={title} sub={sub}><BucketList {...list} /></Card>;
}

/** "hevc" is "HEVC"; a longer name is a word, and stays as it is. */
const codec = (name: string) => (name && name.length <= 5 ? name.toUpperCase() : name);

const accelerator = (name: string) =>
  (name && name !== 'None' && name !== 'Software' ? codec(name) : t('pages.playback.software'));

const CHANNELS: Record<string, string> = {
  1: t('pages.playback.mono'),
  2: t('pages.playback.stereo'),
  6: '5.1',
  8: '7.1',
  Mono: t('pages.playback.mono'),
  Stereo: t('pages.playback.stereo'),
};

const originality = (name: string) =>
  (name === 'original' ? t('pages.playback.original_yes') : t('pages.playback.original_no'));

/** The server says how many there are as a number or as "4 ch", or names the layout. */
function channels(name: string): string {
  if (CHANNELS[name]) return CHANNELS[name];
  if (/^\d+$/.test(name)) return t('pages.playback.channels', { count: Number(name) });
  if (/^\d+ ch$/.test(name)) return t('pages.playback.channels_short', { count: parseInt(name, 10) });
  return name;
}

function PlaybackSkeleton() {
  return (
    <>
      <SkeletonCard height={80} />
      <div className="grid-3">
        <SkeletonCard rows={5} />
        <SkeletonCard rows={5} />
        <SkeletonCard rows={5} />
      </div>
    </>
  );
}
