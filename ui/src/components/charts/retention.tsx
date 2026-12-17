import { Fragment } from 'react';
import { ChartTable } from '@/components/ui/data-table';
import { TipRows } from '@/components/ui/tooltip';
import { clock, num, pct } from '@/lib/format';
import { t } from '@/lib/i18n';
import { Legend } from './legend';
import { type Box, EmptyPlot, Lines, Plot } from './plot';
import { counted, TIME_STEPS } from './scale';
import { SINGLE } from './series';

/** Where in a title people stop, rewind and switch subtitles on, as the API gives it. */
export interface Retention {
  runtime_s: number;
  /** How long each part of it is; the last may be shorter. */
  bucket_s: number;
  /** The share still watching at the edge of every part: one more than there are parts. */
  curve: number[] | null | undefined;
  /** How many rewound to each part. */
  rewinds?: number[] | null;
  /** How many switched subtitles on in each part. */
  subtitles?: number[] | null;
}

export interface RetentionChartProps extends Retention {
  ariaLabel?: string;
  empty?: string;
}

const HEIGHT = 240;
const MARGIN = { left: 40, right: 8, top: 10, bottom: 44 };
/** The marks under the curve stand on this line, in px from the bottom. */
const RUG = 4;
// Two colours already held apart from the curve's in the columns.
const REWIND = 'var(--series-3)', SUBTITLES = 'var(--series-4)';

const at = (counts: number[] | null | undefined, i: number) => Number(counts?.[i]) || 0;
const sum = (counts: number[] | null | undefined) => (counts ?? []).reduce((total, count) => total + (Number(count) || 0), 0);
const partsOf = (curve: Retention['curve']) => Math.max(0, (curve?.length ?? 0) - 1);
/** Where part `i` begins, in seconds. */
const edgeOf = ({ bucket_s, runtime_s }: Retention) => (i: number) => Math.min(i * bucket_s, runtime_s);

/** Where a title loses its viewers: the share still watching all along it, and under that where people rewound to and
 *  where they switched subtitles on. */
export function RetentionChart({
  ariaLabel = t('charts.where_people_stop'), empty = t('charts.not_enough_plays'), ...retention
}: RetentionChartProps) {
  const { runtime_s, bucket_s, curve, rewinds, subtitles } = retention;
  const parts = partsOf(curve);
  const label = t('charts.arrows_aria', { label: ariaLabel });
  if (!parts || !(runtime_s > 0) || !(bucket_s > 0)) return <EmptyPlot className="chart-retention" label={label}>{empty}</EmptyPlot>;

  const edge = edgeOf(retention);
  const x = (seconds: number, box: Box) => box.left + (seconds / runtime_s) * (box.right - box.left);
  const legend = [
    { color: SINGLE, label: t('charts.still_watching') },
    sum(rewinds) > 0 && { color: REWIND, label: t('charts.rewinds'), value: num(sum(rewinds)) },
    sum(subtitles) > 0 && { color: SUBTITLES, label: t('charts.subtitles_switched_on'), value: num(sum(subtitles)) },
  ].filter((item) => item !== false);

  return (
    <Plot
      className="chart-retention"
      label={label}
      height={HEIGHT}
      margin={MARGIN}
      reach={RUG}
      count={parts}
      start="first"
      placeAt={(share) => Math.floor((share * runtime_s) / bucket_s)}
      bandAt={(i, box) => {
        const from = x(edge(i), box);
        return { x: from, width: Math.max(2, x(edge(i + 1), box) - from) };
      }}
      tip={(i) => <PartTip retention={retention} part={i} />}
      draw={(box, band) => (
        <>
          <Curve retention={retention} box={box} x={(seconds) => x(seconds, box)} />
          <Rug retention={retention} box={box} x={(seconds) => x(seconds, box)} />
          {band}
        </>
      )}
    >
      <Legend items={legend} />
    </Plot>
  );
}

interface DrawnProps {
  retention: Retention;
  box: Box;
  /** Where a moment of the title stands, in px. */
  x: (seconds: number) => number;
}

/** The share still watching: each value held from its edge to the next, and the area under it. */
function Curve({ retention, box, x }: DrawnProps) {
  const { runtime_s } = retention, curve = retention.curve!;
  const edge = edgeOf(retention);
  const y = (share: number) => box.bottom - share * (box.bottom - box.top);
  const step = TIME_STEPS.find((seconds) => runtime_s / seconds <= 6) ?? runtime_s;
  const times = Array.from({ length: Math.floor(runtime_s / step) + 1 }, (_, i) => i * step)
    .filter((time) => time === 0 || x(time) + 24 <= box.width);
  const line = curve.slice(1).reduce((d, share, i) => `${d} H${x(edge(i + 1))} V${y(share)}`, `M${x(0)},${y(curve[0]!)}`);

  return (
    <>
      <Lines box={box} ticks={[0, 0.25, 0.5, 0.75, 1]} y={y} write={pct} />
      {times.map((time) => (
        <text key={time} x={x(time)} y={box.bottom + 14} className="tick" textAnchor={time === 0 ? 'start' : 'middle'}>
          {clock(time)}
        </text>
      ))}
      <path className="ret-area" style={{ fill: SINGLE }} d={`${line} V${y(0)} H${x(0)} Z`} />
      <path className="ret-line" style={{ stroke: SINGLE }} d={line} />
    </>
  );
}

/** Under the curve, how many rewound to each part (on its left half) and switched subtitles on in it (on its right). */
function Rug({ retention, box, x }: DrawnProps) {
  const { rewinds, subtitles } = retention;
  const edge = edgeOf(retention);
  const base = box.height - RUG, height = base - box.bottom - 22;
  const most = Math.max(1, ...(rewinds ?? []).map(Number), ...(subtitles ?? []).map(Number));
  const mark = (count: number, color: string, left: number, width: number) => {
    const tall = (count / most) * height;
    return count > 0 && <rect className="ret-mark" style={{ fill: color }} x={left} y={base - tall} width={width} height={tall} />;
  };

  return (
    <>
      <line x1={box.left} x2={box.right} y1={base + 0.5} y2={base + 0.5} className="grid-line" />
      {Array.from({ length: partsOf(retention.curve) }, (_, i) => {
        const left = x(edge(i)), half = Math.max(1, Math.max(1, x(edge(i + 1)) - left) / 2 - 0.5);
        return (
          <Fragment key={i}>
            {mark(at(rewinds, i), REWIND, left, half)}
            {mark(at(subtitles, i), SUBTITLES, left + half + 1, half)}
          </Fragment>
        );
      })}
    </>
  );
}

function PartTip({ retention, part }: { retention: Retention; part: number }) {
  const edge = edgeOf(retention);
  const rewinds = at(retention.rewinds, part), subtitles = at(retention.subtitles, part);
  const rows = [{ color: SINGLE, value: pct(retention.curve![part]), label: t('charts.still_watching_tip') }];
  const add = (color: string, [value, label]: [string, string]) => rows.push({ color, value, label });
  if (rewinds) add(REWIND, counted('charts.rewinds_here', rewinds));
  if (subtitles) add(SUBTITLES, counted('charts.subtitles_here', subtitles));
  return <TipRows title={`${clock(edge(part))} – ${clock(edge(part + 1))}`} rows={rows} />;
}

export function RetentionTable(retention: Retention) {
  const edge = edgeOf(retention);
  const figures = { align: 'right', className: 'mono' } as const;
  return (
    <ChartTable
      rows={Array.from({ length: partsOf(retention.curve) }, (_, part) => part)}
      rowKey={(part) => part}
      columns={[
        { key: 'from', header: t('charts.from'), className: 'mono', value: edge, cell: (part) => clock(edge(part)) },
        { ...figures, key: 'watching', header: t('charts.still_watching'), cell: (part) => pct(retention.curve![part]) },
        { ...figures, key: 'rewinds', header: t('charts.rewinds'), cell: (part) => num(at(retention.rewinds, part)) },
        { ...figures, key: 'subtitles', header: t('charts.subtitles_on'), cell: (part) => num(at(retention.subtitles, part)) },
      ]}
    />
  );
}
