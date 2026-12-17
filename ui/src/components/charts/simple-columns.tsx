import { useMemo } from 'react';
import { ChartTable } from '@/components/ui/data-table';
import { TipRows } from '@/components/ui/tooltip';
import { Columns } from '@/components/columns';
import { type ColumnData, columnsIn } from '@/components/columns.plan';
import { num } from '@/lib/format';
import { t } from '@/lib/i18n';
import { useSame } from '@/lib/morph';
import { EmptyPlot, Plot } from './plot';
import { countTicks } from './scale';
import { SINGLE } from './series';

export interface SimpleColumn {
  /** Under the column. */
  label: string;
  /** In the tooltip and the table, where there is room for more. */
  title?: string;
  value: number | null | undefined;
}

export interface SimpleColumnsProps {
  /** In the order they are drawn. */
  rows: SimpleColumn[] | null | undefined;
  /** A value with its words: `(n) => t('terms.title', { count: n })`. */
  unit?: (value: number) => string;
  ariaLabel?: string;
  empty?: string;
}

const HEIGHT = 200;
const MARGIN = { left: 40, right: 8, top: 10, bottom: 24 };
const LABELS = { apart: 64, beyond: 20 };
const valueOf = (row: SimpleColumn) => Number(row.value) || 0;

/** Columns of one thing: one colour and no legend, since the card's title says what is plotted. Other rows move them. */
export function SimpleColumns({
  rows: given, unit = (count) => t('charts.items', { count }), ariaLabel = t('charts.column_chart'), empty = t('charts.nothing_yet'),
}: SimpleColumnsProps) {
  const rows = useSame(given ?? []);
  const max = Math.max(0, ...rows.map(valueOf));
  const data = useMemo((): ColumnData => ({
    measure: '',
    ticks: countTicks(max).map((value) => ({ value, text: num(value) })),
    labels: LABELS,
    items: rows.map((row) => ({
      key: row.title || row.label,
      label: row.label,
      parts: [{ key: 'one', color: SINGLE, value: valueOf(row) }],
    })),
  }), [rows]);

  const label = t('charts.arrows_aria', { label: ariaLabel });
  if (max <= 0) return <EmptyPlot label={label}>{empty}</EmptyPlot>;

  return (
    <Plot
      label={label}
      height={HEIGHT}
      margin={MARGIN}
      count={rows.length}
      start="last"
      placeAt={(share) => Math.floor(share * rows.length)}
      bandAt={(i, box) => columnsIn(box, rows.length).band(i)}
      tip={(i) => {
        const row = rows[i]!;
        return <TipRows title={row.title || row.label} rows={[{ color: SINGLE, value: unit(valueOf(row)), label: '' }]} />;
      }}
      draw={(box, band) => <Columns data={data} box={box}>{band}</Columns>}
    />
  );
}

export interface SimpleColumnsTableProps {
  rows: SimpleColumn[] | null | undefined;
  /** What its two columns are called. */
  head?: [string, string];
  /** Says a value: as a whole number, unless the chart's have a decimal. */
  write?: (value: number | null | undefined) => string;
}

/** The same as a table, the last first. */
export function SimpleColumnsTable({ rows, head = [t('charts.period'), t('charts.count')], write = num }: SimpleColumnsTableProps) {
  return (
    <ChartTable
      rows={(rows ?? []).map((row, place) => ({ ...row, place })).reverse()}
      rowKey={(row) => row.place}
      columns={[
        { key: 'label', header: head[0], className: 'mono', value: (row) => row.place, cell: (row) => row.title || row.label },
        { key: 'value', header: head[1], align: 'right', className: 'mono', cell: (row) => write(row.value) },
      ]}
    />
  );
}
