// What most pages are about: how far back they look, and whose plays. Both are in the page's address, so that it can be
// kept or sent, and the range is remembered for the next page. Handed to the filters whole: <FilterBar {...scope} />.

import { useState } from 'react';
import { during, keepPeriod, type Period, periodOf } from './period';
import { replaceQuery } from './router';
import { can } from './state';

export interface Scope {
  period: Period;
  /** '' is everybody; several are separated by commas. */
  userId: string;
}

/** The scope an address asks for: for the page, and for the prefetcher before there is one. */
export const scopeOf = (query: URLSearchParams): Scope => ({
  period: periodOf(query),
  userId: can('see_everyone') ? query.get('user_id') || '' : '',
});

/** A page's range and people, and how its filters change them. */
export function useScope(query: URLSearchParams) {
  const [scope, setScope] = useState(() => scopeOf(query));
  const change = (next: Scope) => {
    replaceQuery({ ...during(next.period), user_id: next.userId });
    setScope(next);
  };
  const onPeriod = (period: Period) => {
    keepPeriod(period);
    change({ ...scope, period });
  };
  return { ...scope, onPeriod, onUser: (userId: string) => change({ ...scope, userId }) };
}

/** A page's range, where whose plays it is about is not a choice. */
export function useRange(query: URLSearchParams) {
  const [period, setPeriod] = useState(() => periodOf(query));
  const onPeriod = (next: Period) => {
    keepPeriod(next);
    changeQuery(during(next));
    setPeriod(next);
  };
  return { period, onPeriod };
}

/** Changes a part of the page's address and keeps the rest, which another control wrote. */
export function changeQuery(changes: Parameters<typeof replaceQuery>[0]): void {
  replaceQuery({ ...Object.fromEntries(new URLSearchParams(location.search)), ...changes });
}
