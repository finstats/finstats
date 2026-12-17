import { useMemo } from 'react';
import { ChartTable } from '@/components/ui/data-table';
import { TipRows } from '@/components/ui/tooltip';
import { Columns } from '@/components/columns';
import { type ColumnData, columnsIn } from '@/components/columns.plan';
import { dayLabel, dayLabelLong, dayLabelYear, duration, durationExact, num, parseDay } from '@/lib/format';
import { t } from '@/lib/i18n';
import { useSame } from '@/lib/morph';
import type { DailyRow } from '@/lib/types';
import { Legend } from './legend';
import { EmptyPlot, Plot } from './plot';
import { countTicks, type Metric, timeTicks, written } from './scale';
import { type Series, TYPES } from './series';

export interface ColumnsTableProps {
  daily: DailyRow[] | null | undefined;
  /** What a column is: a day, a week or a month. */
  bucket?: string;
  /** Which keys of `by_type` are stacked, and their colours; the media types unless told otherwise. */
  series?: Series[];
}

export interface ColumnsChartProps extends ColumnsTableProps {
  metric?: Metric;
}

const HEIGHT = 232;
const MARGIN = { left: 44, right: 8, top: 10, bottom: 24 };
const LABELS = { apart: 72, beyond: 24 };

const valueOf = (row: DailyRow, key: string, metric: Metric) => row.by_type?.[key]?.[metric === 'plays' ? 0 : 1] || 0;

/** The scale beside them: whole plays, or lengths of time somebody would count in. */
function scaleOf(metric: Metric, max: number): ColumnData['ticks'] {
  if (metric === 'plays') return countTicks(max).map((value) => ({ value, text: num(value) }));
  const ticks = timeTicks(max);
  const inMinutes = ticks[1]! < 3600;
  const write = (value: number) => (inMinutes ? duration(value) : t('units.hours', { count: value / 3600 }));
  return ticks.map((value) => ({ value, text: value === 0 ? '0' : write(value) }));
}

/** Plays or watch time over time, a column a day (or a week, a month), stacked by media type. Another range moves it. */
export function ColumnsChart({ daily, bucket = 'day', metric = 'watch_s', series = TYPES }: ColumnsChartProps) {
  const rows = useSame(daily ?? []);
  const max = Math.max(0, ...rows.map((row) => row[metric] || 0));
  const used = series.filter(({ key }) => rows.some((row) => valueOf(row, key, metric) > 0));
  const data = useMemo((): ColumnData => ({
    measure: metric,
    ticks: scaleOf(metric, max),
    labels: LABELS,
    items: rows.map((row) => ({
      key: `${bucket} ${row.date}`,
      at: parseDay(row.date).getTime(),
      label: dayLabel(row.date),
      parts: series.map(({ key, color }) => ({ key, color, value: valueOf(row, key, metric) })),
    })),
  }), [rows, bucket, metric, series]);

  const label = t(`charts.columns_aria.${metric}.${bucket === 'week' || bucket === 'month' ? bucket : 'day'}`);
  if (max <= 0) return <EmptyPlot label={label}>{t('plays_table.empty_range')}</EmptyPlot>;

  return (
    <Plot
      label={label}
      height={HEIGHT}
      margin={MARGIN}
      count={rows.length}
      start="last"
      placeAt={(share) => Math.floor(share * rows.length)}
      bandAt={(i, box) => columnsIn(box, rows.length).band(i)}
      tip={(i) => <ColumnTip row={rows[i]!} bucket={bucket} metric={metric} series={used} />}
      draw={(box, band) => <Columns data={data} box={box}>{band}</Columns>}
    >
      {used.length >= 2 && <Legend items={used} />}
    </Plot>
  );
}

function ColumnTip({ row, bucket, metric, series }: { row: DailyRow; bucket: string; metric: Metric; series: Series[] }) {
  const day = dayLabelLong(row.date);
  return (
    <TipRows
      title={bucket === 'week' ? t('charts.week_of', { date: day }) : day}
      rows={series
        .filter(({ key }) => valueOf(row, key, metric) > 0)
        .map(({ key, label, color }) => ({ color, label, value: written(metric, valueOf(row, key, metric)) }))}
      total={{ value: written(metric, row[metric] || 0), label: t('charts.total') }}
    />
  );
}

/** The same as a table, the latest first. */
export function ColumnsTable({ daily, bucket = 'day', series = TYPES }: ColumnsTableProps) {
  return (
    <ChartTable
      rows={[...(daily ?? [])].reverse()}
      rowKey={(row) => row.date}
      columns={[
        {
          key: 'date',
          header: bucket === 'week' ? t('charts.week_of_head') : t('charts.date'),
          className: 'mono',
          value: (row) => parseDay(row.date).getTime(),
          cell: (row) => dayLabelYear(row.date),
        },
        { key: 'plays', header: t('charts.plays'), align: 'right', className: 'mono', cell: (row) => num(row.plays) },
        {
          key: 'watch_s',
          header: t('terms.watch_time'),
          align: 'right',
          className: 'mono',
          cellProps: (row) => ({ title: durationExact(row.watch_s) }),
          cell: (row) => duration(row.watch_s),
        },
        ...series.map(({ key, label }) => ({
          key,
          header: label,
          align: 'right' as const,
          className: 'mono',
          cell: (row: DailyRow) => (valueOf(row, key, 'watch_s') ? duration(valueOf(row, key, 'watch_s')) : '–'),
        })),
      ]}
    />
  );
}
