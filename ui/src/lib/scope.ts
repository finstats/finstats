// What most pages are about: how far back they look, and whose plays. Both are in the page's address, so that it can be
// kept or sent, and the range is remembered for the next page. Handed to the filters whole: <FilterBar {...scope} />.

import { useState } from 'react';
import { replaceQuery } from './router';
import { can, readDays, saveDays } from './state';

export interface Scope {
  /** A number of days; 0 is all time. */
  days: number;
  /** '' is everybody; several are separated by commas. */
  userId: string;
}

/** The scope an address asks for: for the page, and for the prefetcher before there is one. */
export const scopeOf = (query: URLSearchParams): Scope => ({
  days: readDays(query),
  userId: can('see_everyone') ? query.get('user_id') || '' : '',
});

/** A page's range and people, and how its filters change them. */
export function useScope(query: URLSearchParams) {
  const [scope, setScope] = useState(() => scopeOf(query));
  const change = (next: Scope) => {
    replaceQuery({ days: next.days, user_id: next.userId });
    setScope(next);
  };
  const onDays = (days: number) => {
    saveDays(days);
    change({ ...scope, days });
  };
  return { ...scope, onDays, onUser: (userId: string) => change({ ...scope, userId }) };
}

/** A page's range, where whose plays it is about is not a choice. */
export function useRange(query: URLSearchParams) {
  const [days, setDays] = useState(() => readDays(query));
  const onDays = (next: number) => {
    saveDays(next);
    changeQuery({ days: next });
    setDays(next);
  };
  return { days, onDays };
}

/** Changes a part of the page's address and keeps the rest, which another control wrote. */
export function changeQuery(changes: Parameters<typeof replaceQuery>[0]): void {
  replaceQuery({ ...Object.fromEntries(new URLSearchParams(location.search)), ...changes });
}
