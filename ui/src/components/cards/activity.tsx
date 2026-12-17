import { useState } from 'react';
import { ChartCard } from '@/components/ui/card';
import { Segmented } from '@/components/ui/segmented';
import { StatTile, StatTiles } from '@/components/ui/stat-tile';
import { ColumnsChart, ColumnsTable, Heatmap, HeatmapTable, Sparkline } from '@/components/charts';
import { compact, duration, durationExact, num } from '@/lib/format';
import { t } from '@/lib/i18n';
import { daysIn, type Period, periodName } from '@/lib/period';
import { store } from '@/lib/store';
import type { DailyRow, HeatmapData } from '@/lib/types';

const METRIC_KEY = 'finstats.metric';
type Metric = 'watch_s' | 'plays';
const METRICS: { value: Metric; label: string }[] = [
  { value: 'watch_s', label: t('terms.watch_time') },
  { value: 'plays', label: t('widgets.plays') },
];
const storedMetric = (): Metric => (store.get(METRIC_KEY) === 'plays' ? 'plays' : 'watch_s');

export interface ActivityCardProps {
  daily: DailyRow[] | null | undefined;
  bucket?: string;
  title?: string;
}

/** Plays over time by media type, as watch time or as plays; which one is remembered. */
export function ActivityCard({ daily, bucket, title = t('widgets.activity.title') }: ActivityCardProps) {
  const [metric, setMetric] = useState(storedMetric);
  const measure = (value: Metric) => {
    setMetric(value);
    store.set(METRIC_KEY, value);
  };
  return (
    <ChartCard
      title={title}
      sub={bucket === 'week' ? t('widgets.activity.per_week') : t('widgets.activity.per_day')}
      controls={<Segmented size="sm" label={t('widgets.activity.measure')} value={metric} options={METRICS} onChange={measure} />}
      chart={<ColumnsChart daily={daily} bucket={bucket} metric={metric} />}
      table={<ColumnsTable daily={daily} bucket={bucket} />}
    />
  );
}

export interface HeatmapCardProps {
  data: HeatmapData | null | undefined;
  title?: string;
}

/** When in the week things are watched. */
export function HeatmapCard({ data, title = t('widgets.heatmap.title') }: HeatmapCardProps) {
  return (
    <ChartCard
      title={title}
      sub={t('widgets.heatmap.sub')}
      chart={<Heatmap data={data} metric="plays" />}
      table={<HeatmapTable data={data} />}
    />
  );
}

interface Totals {
  watch_s?: number;
  plays?: number;
  active_users?: number;
  distinct_items?: number;
}

export interface OverviewTilesProps {
  totals: Totals | null | undefined;
  /** The same figures of the period before, where there is one to compare with. */
  previous?: Totals | null;
  daily?: DailyRow[] | null;
  period: Period;
  /** It is about one person, so how many were active says nothing. */
  scoped?: boolean;
}

/** The figures a period comes down to, each with how it moved. */
export function OverviewTiles({ totals, previous, daily, period, scoped }: OverviewTilesProps) {
  const tile = (key: keyof Totals) => ({
    current: totals?.[key],
    previous: previous?.[key],
    vsLabel: period === 365 ? t('widgets.tiles.vs_year') : t('widgets.tiles.vs_days', { count: daysIn(period) }),
    hint: periodName(period),
  });
  const counted = (key: keyof Totals) => ({ ...tile(key), value: compact(totals?.[key]), title: num(totals?.[key]) });
  // A small chart that has no shape to show takes no room either.
  const spark = (key: 'watch_s' | 'plays') => {
    const values = (daily ?? []).map((row) => row[key]);
    return values.length > 1 && values.some((value) => (value || 0) > 0) && <Sparkline values={values} />;
  };

  return (
    <StatTiles>
      <StatTile
        {...tile('watch_s')}
        label={t('terms.watch_time')}
        value={duration(totals?.watch_s)}
        title={durationExact(totals?.watch_s)}
        spark={spark('watch_s')}
      />
      <StatTile {...counted('plays')} label={t('widgets.plays')} spark={spark('plays')} />
      {!scoped && <StatTile {...counted('active_users')} label={t('widgets.tiles.active_users')} />}
      <StatTile {...counted('distinct_items')} label={t('widgets.tiles.distinct_titles')} />
    </StatTiles>
  );
}
