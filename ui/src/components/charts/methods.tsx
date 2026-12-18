// Parts of a whole as one bar, and how plays reached their players.

import { type FocusEvent, type PointerEvent, useRef } from 'react';
import { PlainTable } from '@/components/ui/data-table';
import { EmptyChart } from '@/components/ui/empty';
import { hideTip, showTip, TipRows } from '@/components/ui/tooltip';
import { play } from '@/finmotion/motion';
import { num, pct } from '@/lib/format';
import { t } from '@/lib/i18n';
import { useMove, useSame } from '@/lib/morph';
import type { Bucket } from '@/lib/types';
import { Legend } from './legend';
import { type Metric, written } from './scale';
import { METHODS } from './series';

export interface StackedBarItem {
  label: string;
  color: string;
  value: number;
  /** The value as it is written. */
  display: string;
}

/** A whole and its parts, six at the most: one bar, and under it every part with its figure. */
export function StackedBar({ items, ariaLabel }: { items: StackedBarItem[]; ariaLabel?: string }) {
  const total = items.reduce((sum, item) => sum + (item.value || 0), 0);
  if (total <= 0) return <EmptyChart>{t('plays_table.empty_range')}</EmptyChart>;
  const parts = items.map((item) => ({ ...item, share: (item.value || 0) / total }));

  return (
    <div className="sbar-wrap">
      <Bar parts={parts} ariaLabel={ariaLabel} />
      <ul className="legend legend-values">
        {parts.map(({ label, color, display, share }) => (
          <li key={label}>
            <span className="legend-swatch" style={{ background: color }} />
            <span className="legend-name">{label}</span>
            <span className="legend-value mono">{display}</span>
            <span className="legend-pct mono">{pct(share, 1)}</span>
          </li>
        ))}
      </ul>
    </div>
  );
}

type Part = StackedBarItem & { share: number };

function Bar({ parts, ariaLabel }: { parts: Part[]; ariaLabel?: string }) {
  // Given others, each part goes from the share it had, and a new one from nothing.
  const bar = useRef<HTMLDivElement>(null);
  const drawn = parts.filter(({ share }) => share > 0);
  const shares = useSame(drawn.map(({ label, share }) => ({ label, share })));
  useMove(shares, (before) => {
    shares.forEach(({ label, share }, i) => {
      const was = before.find((part) => part.label === label)?.share ?? 0;
      play(bar.current!.children[i]!, [{ flexGrow: was }, { flexGrow: share }], 'glide', { fill: 'none' });
    });
  });

  return (
    <div ref={bar} className="sbar" role="group" aria-label={ariaLabel}>
      {drawn.map(({ label, color, display, share }) => {
        const show = (event: PointerEvent<HTMLElement> | FocusEvent<HTMLElement>) => showTip(
          event.currentTarget.getBoundingClientRect(),
          <TipRows title={label} rows={[{ color, value: display, label: pct(share, 1) }]} />,
        );
        return (
          <div
            key={label}
            className="sbar-seg"
            tabIndex={0}
            style={{ flexGrow: share, background: color }}
            aria-label={`${label}: ${display}, ${pct(share, 1)}`}
            onPointerEnter={show}
            onFocus={show}
            onPointerLeave={hideTip}
            onBlur={hideTip}
          />
        );
      })}
    </div>
  );
}

/** How much was played directly, remuxed and transcoded. */
export function MethodsBar({ methods, metric = 'plays' }: { methods: Bucket[] | null | undefined; metric?: Metric }) {
  const given = methods ?? [];
  const item = (label: string, color: string, value: number) => ({ label, color, value, display: written(metric, value) });

  const items = METHODS.flatMap(({ key, label, color }) => {
    const method = given.find(({ name }) => name === key);
    return method ? [item(label, color, method[metric] || 0)] : [];
  });
  const others = given
    .filter(({ name }) => !METHODS.some(({ key }) => key === name))
    .reduce((sum, method) => sum + (method[metric] || 0), 0);
  if (others > 0) items.push(item(t('common.other'), 'var(--series-4)', others));

  return <StackedBar items={items} ariaLabel={t('charts.methods_aria')} />;
}

export const MethodLegend = () => <Legend items={METHODS} />;

export interface ClientMethodsRow {
  client?: string | null;
  direct_play?: number | null;
  direct_stream?: number | null;
  transcode?: number | null;
}

// In METHODS' order.
const COUNTS = ['direct_play', 'direct_stream', 'transcode'] as const;
const PARTS = METHODS.map((method, i) => ({ ...method, of: (row: ClientMethodsRow) => row[COUNTS[i]!] || 0 }));
const totalOf = (row: ClientMethodsRow) => PARTS.reduce((sum, { of }) => sum + of(row), 0);

/** Which clients play directly and which need a transcode: a small bar of the three for each. */
export function ClientMethods({ rows: given }: { rows: ClientMethodsRow[] | null | undefined }) {
  const rows = (given ?? []).filter((row) => row && totalOf(row) > 0);
  if (!rows.length) return <EmptyChart small>{t('plays_table.empty_range')}</EmptyChart>;
  return (
    <PlainTable
      dense
      wrapHeads
      className="cm-table"
      rows={rows}
      rowKey={(row) => row.client ?? ''}
      columns={[
        {
          key: 'client',
          header: t('plays_table.client'),
          rowHeader: true,
          className: 'cm-client',
          cellProps: (row) => ({ title: row.client ?? '' }),
          cell: (row) => row.client || t('charts.unknown_client'),
        },
        {
          key: 'split',
          header: <span className="sr-only">{t('charts.split')}</span>,
          sort: false,
          headerProps: { className: 'cm-barcol' },
          className: 'cm-barcol',
          cell: (row) => <Split row={row} />,
        },
        ...PARTS.map(({ key, label, of }) => ({
          key,
          header: label,
          align: 'right' as const,
          className: 'mono',
          cell: (row: ClientMethodsRow) => (of(row) ? num(of(row)) : <span className="muted">0</span>),
        })),
      ]}
    />
  );
}

function Split({ row }: { row: ClientMethodsRow }) {
  const total = totalOf(row);
  const words = PARTS.map(({ label, of }) => `${label} ${pct(of(row) / total)}`).join(', ');
  return (
    <span className="sbar sbar-sm" role="img" aria-label={words}>
      {PARTS.filter(({ of }) => of(row) > 0).map(({ key, color, of }) => (
        <span key={key} className="sbar-seg" style={{ flexGrow: of(row), background: color }} />
      ))}
    </span>
  );
}
