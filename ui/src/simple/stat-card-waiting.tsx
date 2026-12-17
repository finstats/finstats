import { Skeleton, SkeletonLine } from '@/components/ui/skeleton';
import { StatCard } from '@/components/ui/stat-card';

export interface StatCardWaitingProps {
  rows: number;
  ranked?: boolean;
  /** What will lead it: a title's poster, which makes it taller, or a square (a tile, an avatar). */
  picture?: 'poster' | 'square';
}

/** The card itself, with a bar where each of its words will be, so it is as tall as the one that comes. */
export function StatCardWaiting({ rows, ranked = false, picture = 'square' }: StatCardWaitingProps) {
  return (
    <StatCard
      title={<SkeletonLine width={150} height={10} />}
      ranked={ranked}
      picture={picture === 'poster' ? <Skeleton className="fui-poster" /> : <Skeleton style={{ width: 64, height: 64 }} />}
      rows={Array.from({ length: rows }, () => ({
        name: <SkeletonLine width="60%" height={8} />,
        value: <SkeletonLine width={24} height={8} />,
      }))}
    />
  );
}
