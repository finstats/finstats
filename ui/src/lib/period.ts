// How far back a page looks: the last so many days, or the days from one to another that somebody picked. In an address
// and in a question to the API it is `days=30`, or `from=2026-10-01&to=2026-10-31`, both days included.

import { dateFormatChoice, dayLabelYear, parseDay } from './format';
import { lang, t } from './i18n';
import { store } from './store';

/** From one day to another, as `YYYY-MM-DD`; both are in it. */
export interface DaySpan { from: string; to: string }

/** A number of days back from today, 0 for all time; or a span. */
export type Period = number | DaySpan;

/** The ranges a page offers by name. */
export const RANGES = [
  { value: 7, label: t('range.7.short'), long: t('range.7.long') },
  { value: 30, label: t('range.30.short'), long: t('range.30.long') },
  { value: 90, label: t('range.90.short'), long: t('range.90.long') },
  { value: 365, label: t('range.365.short'), long: t('range.365.long') },
  { value: 0, label: t('range.0.short'), long: t('range.0.long') },
];
const USUAL = RANGES[1]!;

export const isSpan = (period: Period): period is DaySpan => typeof period === 'object';

/** A period as an address and the API take it. What it is not is said too, so that one replaces the other. */
export const during = (period: Period) =>
  (isSpan(period) ? { days: undefined, ...period } : { days: period, from: undefined, to: undefined });

/** The same for a link: `days=30`, `from=…&to=…`. */
export const inLink = (period: Period): string => (isSpan(period) ? `from=${period.from}&to=${period.to}` : `days=${period}`);

const DAY = /^\d{4}-\d{2}-\d{2}$/;
const isDay = (text: string | null | undefined): text is string =>
  !!text && DAY.test(text) && parseDay(text).getDate() === Number(text.slice(8));
/** Two ends the other way round are the same span, as the server has it too. */
function spanOf(a: string | null | undefined, b: string | null | undefined): DaySpan | null {
  if (!isDay(a) || !isDay(b)) return null;
  return a <= b ? { from: a, to: b } : { from: b, to: a };
}

// ---------------------------------------------------------------- what is kept in this browser

const KEY = 'finstats.days', RECENT_KEY = 'finstats.spans', MOST_RECENT = 4;

/** `30`, `2026-10-01..2026-10-31`: as this browser keeps it. */
const written = (period: Period) => (isSpan(period) ? `${period.from}..${period.to}` : String(period));
function read(text: string | null): Period | null {
  if (!text) return null;
  const [from, to] = text.split('..');
  if (to !== undefined) return spanOf(from, to);
  return RANGES.some((range) => range.value === Number(text)) ? Number(text) : null;
}

/** The period an address names, else the last one chosen, else 30 days. */
export function periodOf(query: URLSearchParams): Period {
  return spanOf(query.get('from'), query.get('to')) ?? read(query.get('days')) ?? read(store.get(KEY)) ?? USUAL.value;
}

/** The spans chosen lately, the newest first. */
export const recentSpans = (): DaySpan[] =>
  (store.get(RECENT_KEY) ?? '').split(',').map(read).filter((period): period is DaySpan => period !== null && isSpan(period));

/** Keeps a choice for the next page, and a span among the recent ones. */
export function keepPeriod(period: Period): void {
  store.set(KEY, written(period));
  if (!isSpan(period)) return;
  const others = recentSpans().filter((span) => written(span) !== written(period));
  store.set(RECENT_KEY, [period, ...others].slice(0, MOST_RECENT).map(written).join(','));
}

// ---------------------------------------------------------------- in words

const dayMonthYear = new Intl.DateTimeFormat(lang(), { day: 'numeric', month: 'short', year: 'numeric' });

/** "Last 30 days", "1 – 31 Oct 2026". */
export function periodName(period: Period): string {
  if (!isSpan(period)) return (RANGES.find((range) => range.value === period) ?? USUAL).long;
  const { from, to } = period;
  if (from === to) return dayLabelYear(from);
  // In the format this browser chose, each day is written out.
  return dateFormatChoice() ? `${dayLabelYear(from)} – ${dayLabelYear(to)}` : dayMonthYear.formatRange(parseDay(from), parseDay(to));
}

/** The same within a line of text: "last 30 days". A date keeps its capitals. */
export const inASentence = (period: Period): string => (isSpan(period) ? periodName(period) : periodName(period).toLowerCase());

/** How many days it is of; 0 is all time. */
export const daysIn = (period: Period): number =>
  (isSpan(period) ? Math.round((parseDay(period.to).getTime() - parseDay(period.from).getTime()) / 86_400_000) + 1 : period);
