import { useEffect, useRef, useState } from 'react';
import { EmptyChart } from '@/components/ui/empty';
import { hideTip, showTip, TipRows } from '@/components/ui/tooltip';
import { cn } from '@/finui/cn';
import { pct } from '@/lib/format';
import { t } from '@/lib/i18n';
import { lerp, useMorph, useSame, type Way } from '@/lib/morph';
import type { Bucket } from '@/lib/types';
import { type Metric, written } from './scale';
import { SINGLE } from './series';

export interface RadarChartProps {
  buckets: Bucket[] | null | undefined;
  metric?: Metric;
  ariaLabel?: string;
  empty?: string;
}

const WIDTH = 520, HEIGHT = 360;
const CENTRE = { x: WIDTH / 2, y: HEIGHT / 2 + 4 };
const RADIUS = 118;
const MOST = 12;
const STEP: Record<string, number> = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 };

interface Point { x: number; y: number }
const pointsOf = (points: Point[]) => points.map(({ x, y }) => `${x.toFixed(1)},${y.toFixed(1)}`).join(' ');

/**
 * Up to twelve buckets, one spoke each, clockwise from the top in the order given: the *shape* of somebody's taste at a
 * glance. The list with the actual values stays one click away, and every point answers to hover and the arrow keys.
 */
export function RadarChart({
  buckets, metric = 'watch_s', ariaLabel = t('charts.radar_chart'), empty = t('charts.nothing_recorded'),
}: RadarChartProps) {
  const spokes = (buckets ?? []).filter((bucket) => bucket.name !== 'Other' && Number(bucket[metric]) > 0).slice(0, MOST);
  if (spokes.length < 3) return <EmptyChart small>{spokes.length ? t('charts.radar_too_few') : empty}</EmptyChart>;
  return <Radar spokes={spokes} metric={metric} ariaLabel={ariaLabel} />;
}

/** How far out the shape reaches along each spoke, in px. */
type Reach = number[];

/** How far out it reaches at a part of the way round: on a corner its own, between two on the straight line. */
export function reachAt(reach: Reach, turn: number): number {
  const n = reach.length, i = Math.floor(turn * n + 1e-9) % n;
  const part = Math.max(0, turn * n - i);
  const a = reach[i]!, b = reach[(i + 1) % n]!, step = (2 * Math.PI) / n;
  return part < 1e-6 ? a : (a * b * Math.sin(step)) / (a * Math.sin(part * step) + b * Math.sin((1 - part) * step));
}

/** Each corner goes from as far out as the shape before it reached that way. */
const reshape: Way<Reach> = (from, to) => {
  const start = to.map((_, i) => reachAt(from, i / to.length));
  return (p) => to.map((reach, i) => lerp(start[i]!, reach, p));
};

function Radar({ spokes, metric, ariaLabel }: { spokes: Bucket[]; metric: Metric; ariaLabel: string }) {
  const dots = useRef<(SVGCircleElement | null)[]>([]);
  const [reading, setReading] = useState(-1);
  useEffect(() => hideTip, []);
  const valueOf = (bucket: Bucket) => Number(bucket[metric]) || 0;

  const max = Math.max(...spokes.map(valueOf));
  const total = spokes.reduce((sum, bucket) => sum + valueOf(bucket), 0);
  /** `radius` px out along spoke `i`. */
  const along = (i: number, radius: number): Point => {
    const angle = -Math.PI / 2 + (i * 2 * Math.PI) / spokes.length;
    return { x: CENTRE.x + Math.cos(angle) * radius, y: CENTRE.y + Math.sin(angle) * radius };
  };
  // A square-root scale: with a linear one a single dominant genre flattens everything else into the centre.
  const reach = useMorph(useSame(spokes.map((bucket) => RADIUS * Math.max(0.06, Math.sqrt(valueOf(bucket) / max)))), reshape);
  const points = spokes.map((_, i) => along(i, reach[i] ?? 0));

  function read(i: number) {
    setReading(i);
    if (i < 0) { hideTip(); return; }
    const bucket = spokes[i]!;
    const share = pct(valueOf(bucket) / total);
    const row = { color: SINGLE, value: written(metric, valueOf(bucket)), label: t('charts.of_these', { share }) };
    showTip(dots.current[i]!.getBoundingClientRect(), <TipRows title={bucket.name} rows={[row]} />);
  }

  return (
    <div
      className="chart radar"
      tabIndex={0}
      role="group"
      aria-label={t('charts.arrows_aria', { label: ariaLabel })}
      onBlur={() => read(-1)}
      onKeyDown={(event) => {
        if (event.key === 'Escape') read(-1);
        const step = STEP[event.key];
        if (!step) return;
        event.preventDefault();
        read((reading + step + spokes.length) % spokes.length);
      }}
    >
      <svg viewBox={`0 0 ${WIDTH} ${HEIGHT}`} className="radar-svg" role="img" aria-hidden="true">
        {[0.25, 0.5, 0.75, 1].map((share) => (
          <polygon key={share} points={pointsOf(spokes.map((_, i) => along(i, RADIUS * share)))} className="radar-ring" />
        ))}
        {spokes.map((_, i) => {
          const { x, y } = along(i, RADIUS);
          return <line key={i} x1={CENTRE.x} y1={CENTRE.y} x2={x.toFixed(1)} y2={y.toFixed(1)} className="radar-spoke" />;
        })}
        <polygon points={pointsOf(points)} className="radar-area" />
        {spokes.map(({ name }, i) => <SpokeLabel key={name} name={name} at={along(i, RADIUS + 16)} />)}
        {points.map(({ x, y }, i) => (
          <circle
            key={i}
            ref={(dot) => { dots.current[i] = dot; }}
            cx={x.toFixed(1)}
            cy={y.toFixed(1)}
            r={4.5}
            className={cn('radar-dot', i === reading && 'is-active')}
          />
        ))}
        {/* Generous unseen targets: a dot of 9 px is a pinpoint. */}
        {points.map(({ x, y }, i) => (
          <circle
            key={i}
            cx={x.toFixed(1)}
            cy={y.toFixed(1)}
            r={14}
            className="radar-hit"
            onPointerEnter={() => read(i)}
            onPointerLeave={() => read(-1)}
          />
        ))}
      </svg>
    </div>
  );
}

/** A name beyond the end of its spoke, on the side it has room. */
function SpokeLabel({ name, at: { x, y } }: { name: string; at: Point }) {
  const beside = x > CENTRE.x ? 'start' : 'end';
  const lower = y > CENTRE.y + RADIUS * 0.6 ? 10 : 4;
  const down = y < CENTRE.y - RADIUS * 0.6 ? -2 : lower;
  const anchor = Math.abs(x - CENTRE.x) < 8 ? 'middle' : beside;
  return (
    <text x={x.toFixed(1)} y={(y + down).toFixed(1)} textAnchor={anchor} className="radar-label">
      {name.length > 18 ? `${name.slice(0, 17)}…` : name}
    </text>
  );
}
