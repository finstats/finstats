// The filters of a paged list, kept in the page's address: it opens with what the address says, and writes every change
// back to it, so a reload, a bookmark and Back show the same list.

import { useState } from 'react';
import type { SortDir } from '@/components/ui/data-table';
import { useLatest } from './hooks';
import { replaceQuery } from './router';

export interface ListFilters {
  /** The column the server sorts by; '' is the list's own order. */
  sort: string;
  dir: SortDir | '';
  page: number;
}

/** Stands where a count will be: an empty line has no height, and what is under it would move when the number comes. */
export const NO_COUNT_YET = '\u00a0';

type Query = Parameters<typeof replaceQuery>[0];

export const pageOf = (query: URLSearchParams): number => Math.max(1, Number(query.get('page')) || 1);

/** The order and the page an address asks for. */
export const listFiltersOf = (query: URLSearchParams): ListFilters => ({
  sort: query.get('sort') || '',
  dir: (query.get('dir') || '') as ListFilters['dir'],
  page: pageOf(query),
});

/** `toQuery` says how the filters are written in the address, where it is not as they are. The page is always added. */
export function useFilters<F extends { page: number }>(
  initial: F,
  toQuery: (filters: F) => Query = (filters) => ({ ...filters }) as Query,
) {
  const [filters, setFilters] = useState(initial);
  const latest = useLatest(filters);

  /** Another filter or another order is another list, shown from its first page. */
  function change(changed: Partial<F>): void {
    const next = { ...latest.current, page: 1, ...changed };
    latest.current = next;
    setFilters(next);
    replaceQuery({ ...toQuery(next), page: next.page > 1 ? next.page : '' });
  }

  function toPage(page: number): void {
    change({ page } as Partial<F>);
    window.scrollTo({ top: 0 });
  }

  return { filters, change, toPage };
}
