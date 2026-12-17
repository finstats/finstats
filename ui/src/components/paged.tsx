import type { ReactNode } from 'react';
import { Pagination } from '@/components/ui/pagination';
import { useLeaveEmptyPage } from '@/lib/data';

export interface PagedProps {
  /** How many of the list this page holds. */
  shown: number;
  page: number;
  perPage: number;
  /** How many there are on all the pages. */
  total: number;
  onPage: (page: number) => void;
  /** Instead of the list, when there is nothing in it at all. */
  empty: ReactNode;
  children: ReactNode;
}

/** One page of a long list, and the way to the others. */
export function Paged({ shown, page, perPage, total, onPage, empty, children }: PagedProps) {
  const leaving = useLeaveEmptyPage({ shown, page, perPage, total }, onPage);
  if (leaving) return null;
  if (!shown) return <>{empty}</>;
  return (
    <>
      {children}
      {total > perPage && <Pagination page={page} perPage={perPage} total={total} onPage={onPage} />}
    </>
  );
}
