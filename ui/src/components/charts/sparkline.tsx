import { Sparkline as Line } from '@/components/ui/sparkline';

export interface SparklineProps {
  values: (number | null | undefined)[] | null | undefined;
  width?: number;
  height?: number;
}

/** A line small enough to stand beside a number, its last point marked: FinUI's, bent by FinMotion when the values change.
 *  Nothing when there is no shape to show. */
export function Sparkline({ values, width = 104, height = 30 }: SparklineProps) {
  const points = (values ?? []).map((value) => Number(value) || 0);
  if (points.length < 2 || Math.max(...points) <= 0) return null;
  return <Line values={points} width={width} height={height} area={false} />;
}
