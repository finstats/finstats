import { ChartTable } from '@/components/ui/data-table';
import { num } from '@/lib/format';
import { t } from '@/lib/i18n';
import type { HeatmapData } from '@/lib/types';
import { DAYS, HOURS, two } from './heatmap';

/** The plays of every hour, as a table. */
export function HeatmapTable({ data }: { data: HeatmapData | null | undefined }) {
  return (
    <ChartTable
      dense
      rows={DAYS.map((name, day) => ({ name, day, plays: data?.plays?.[day] }))}
      rowKey={(row) => row.day}
      columns={[
        { key: 'day', header: t('charts.plays'), rowHeader: true, value: (row) => row.day, cell: (row) => row.name },
        ...HOURS.map((hour) => ({
          key: two(hour),
          header: two(hour),
          align: 'right' as const,
          className: 'mono',
          cell: (row: { plays?: number[] }) => num(row.plays?.[hour]),
        })),
      ]}
    />
  );
}
