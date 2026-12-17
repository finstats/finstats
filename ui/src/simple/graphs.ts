// What Simple mode's Graphs ask for: the tab, how far back, the measure and the people, kept in the address, and one
// tab's answers in one go.

import { api } from '@/lib/api';
import { t } from '@/lib/i18n';
import { can } from '@/lib/state';
import { store } from '@/lib/store';
import type { HeatmapData } from '@/lib/types';
import { type Measure, readMeasure } from './measure';

export type GraphTab = 'media' | 'streams' | 'totals';
export const TABS: { key: GraphTab; label: string }[] = [
  { key: 'media', label: t('simple.graphs.tab.media') },
  { key: 'streams', label: t('simple.graphs.tab.streams') },
  { key: 'totals', label: t('simple.graphs.tab.totals') },
];

export interface GraphScope {
  tab: GraphTab;
  days: number;
  /** For the totals, which count in months. */
  months: number;
  by: Measure;
  /** Ids with commas between; '' is everybody. */
  users: string;
}

export const DAYS_KEY = 'finstats.simpleGraphDays', MONTHS_KEY = 'finstats.simpleGraphMonths';
export const MOST_DAYS = 3650, MOST_MONTHS = 120;

/** The address first, then this browser's last choice, then 30 days or 12 months. */
export function graphScope(query: URLSearchParams): GraphScope {
  const first = (name: string, key: string, most: number) =>
    [Number(query.get(name)), Number(store.get(key))].find((n) => Number.isInteger(n) && n >= 1 && n <= most);
  return {
    tab: TABS.find(({ key }) => key === query.get('tab'))?.key ?? 'media',
    days: first('days', DAYS_KEY, MOST_DAYS) ?? 30,
    months: first('months', MONTHS_KEY, MOST_MONTHS) ?? 12,
    by: readMeasure(query),
    users: can('see_everyone') ? query.get('user_id') ?? '' : '',
  };
}

/** The scope as an address has it: only what is not as it is to begin with. */
export const addressOf = ({ tab, days, months, by, users }: GraphScope) => ({
  tab: tab === 'media' ? null : tab,
  days: days === 30 ? null : days,
  months: months === 12 ? null : months,
  by: by === 'plays' ? null : by,
  user_id: users || null,
});

// ---------------------------------------------------------------- the answers

/** Plays and seconds. */
export type Pair = [plays: number, watched: number];
/** `/api/stats/split`: a row per day, person, app… each split into parts (media types, play methods). */
export interface Split {
  bucket?: string;
  keys?: string[];
  rows: { date?: string; name?: string; by?: Record<string, Pair> }[];
}
export interface Peaks { bucket?: string; series?: { date: string; peak: number; by?: Record<string, number> }[] }

/** `days` and `months` are what the answer is of, so that a page never heads the last one with the next one's words. */
interface Span { days: number; months: number }
export type GraphAnswer = Span & (
  | { tab: 'media'; daily: Split; heat: HeatmapData & { by_type?: ByType }; clients: Split; users: Split | null }
  | { tab: 'streams'; daily: Split; peaks: Peaks | null; source: Split; stream: Split; clients: Split; users: Split | null }
  | { tab: 'totals'; monthly: Split }
);
export type ByType = Record<string, { weekday?: Pair[]; hour?: Pair[] }>;

/** The days from the first of the month `months - 1` months back to today, both counted: the window of "last N months". */
export function monthsAsDays(months: number, now = new Date()): number {
  const today = new Date(now.getFullYear(), now.getMonth(), now.getDate());
  const first = new Date(now.getFullYear(), now.getMonth() - (months - 1), 1);
  return Math.round((today.getTime() - first.getTime()) / 86_400_000) + 1;
}

/** One tab's data. Shared with the prefetcher, so both ask for exactly the same addresses. */
export async function loadGraphs({ tab, days, months, by, users }: GraphScope, signal: AbortSignal): Promise<GraphAnswer> {
  const scope = { days, user_id: users };
  const split = (group: string, of: string, more = {}): Promise<Split> =>
    api.get('/stats/split', { ...scope, group, by: of, ...more }, { signal });
  // The top tens are ranked by what is drawn.
  const ranked = (group: string, of: string) => split(group, of, { limit: 10, sort: by === 'duration' ? 'watch' : undefined });
  const people = (of: string) => (can('see_everyone') ? ranked('user', of) : null);

  if (tab === 'totals') {
    return { tab, days, months, monthly: await split('month', 'type', { days: monthsAsDays(months) }) };
  }
  if (tab === 'streams') {
    const [daily, insights, source, stream, clients, viewers] = await Promise.all([
      split('day', 'method'),
      api.get('/stats/insights', { ...scope, parts: 'concurrency' }, { signal }),
      ranked('source_resolution', 'method'),
      ranked('stream_resolution', 'method'),
      ranked('client', 'method'),
      people('method'),
    ]);
    return { tab, days, months, daily, peaks: insights?.concurrency, source, stream, clients, users: viewers };
  }
  const [daily, heat, clients, viewers] = await Promise.all([
    split('day', 'type'),
    api.get('/stats/heatmap', scope, { signal }),
    ranked('client', 'type'),
    people('type'),
  ]);
  return { tab, days, months, daily, heat, clients, users: viewers };
}
