import { useMemo } from 'react';
import { lerp, useMorph, useSame, type Way } from '@/lib/morph';

export interface SparklineProps {
  values: (number | null | undefined)[] | null | undefined;
  width?: number;
  height?: number;
}

// The last point is a dot of radius 3.5 with a 2 px ring: 5 px of room keeps all of it inside the drawing.
const ROOM = 5;

/** A line small enough to stand beside a number, its last point marked. Nothing when there is no shape to show. Other
 *  values bend it. */
export function Sparkline({ values, width = 104, height = 30 }: SparklineProps) {
  const points = useSame((values ?? []).map((value) => Number(value) || 0));
  if (points.length < 2 || Math.max(...points) <= 0) return null;
  return <Line values={points} width={width} height={height} />;
}

type Points = [x: number, y: number][];

function Line({ values, width, height }: { values: number[]; width: number; height: number }) {
  const target = useMemo((): Points => {
    const max = Math.max(...values), last = values.length - 1;
    return values.map((value, i) => [ROOM + (i / last) * (width - ROOM * 2), height - ROOM - (value / max) * (height - ROOM * 2)]);
  }, [values, width, height]);
  const points = useMorph(target, bend);
  const [x, y] = points[points.length - 1]!;

  return (
    <svg className="spark" width={width} height={height} viewBox={`0 0 ${width} ${height}`} aria-hidden="true">
      <polyline
        points={points.map((point) => point.map((at) => at.toFixed(1)).join()).join(' ')}
        fill="none"
        style={{ stroke: 'var(--spark)' }}
        strokeWidth={1.5}
        strokeLinejoin="round"
        strokeLinecap="round"
      />
      <circle cx={x} cy={y} r={3.5} style={{ fill: 'var(--peak)', stroke: 'var(--bg-2)' }} strokeWidth={2} />
    </svg>
  );
}

/** The height of a line of straight pieces at `x`; past its ends it stays level. */
export function heightAt(points: Points, x: number): number {
  const i = points.findIndex((point) => point[0] >= x);
  if (i < 0) return points[points.length - 1]![1];
  const [toX, toY] = points[i]!, [fromX, fromY] = points[Math.max(0, i - 1)]!;
  return toX === fromX ? toY : lerp(fromY, toY, (x - fromX) / (toX - fromX));
}

/** Every corner either line has is on the way, so each is whole at its end of it. */
const bend: Way<Points> = (from, to) => {
  const corners = [...new Set([...from, ...to].map(([x]) => x))].sort((a, b) => a - b);
  return (p) => corners.map((x) => [x, lerp(heightAt(from, x), heightAt(to, x), p)]);
};
