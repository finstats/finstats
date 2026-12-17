// Days, months and hours as the recap writes them, on the page and in the story.

import { parseDay, upToOneDecimal } from '@/lib/format';
import { lang } from '@/lib/i18n';

const formatter = (options: Intl.DateTimeFormatOptions) => {
  const format = new Intl.DateTimeFormat(lang(), options);
  return (day: Date) => format.format(day);
};

/** "March" */
export const monthName = formatter({ month: 'long' });
/** "Mar" */
export const monthShort = formatter({ month: 'short' });
/** "March 2025" */
export const monthAndYear = formatter({ month: 'long', year: 'numeric' });
/** "14 March" */
export const dayMonth = formatter({ day: 'numeric', month: 'long' });
/** "Saturday 14 March" */
export const longDate = formatter({ weekday: 'long', day: 'numeric', month: 'long' });

/** "Saturday 14 March", from '2026-03-14'. */
export const longDay = (day: string) => longDate(parseDay(day));

/** "1–9 February" or "28 January – 3 February" */
const range = new Intl.DateTimeFormat(lang(), { day: 'numeric', month: 'long' });
export const dayRange = (from: string, to: string) =>
  (from === to ? dayMonth(parseDay(from)) : range.formatRange(parseDay(from), parseDay(to)));

const sevenDays = [0, 1, 2, 3, 4, 5, 6].map((i) => new Date(2024, 0, 1 + i)); // 1 January 2024 was a Monday
/** Monday first. */
export const WEEKDAYS = sevenDays.map(formatter({ weekday: 'long' }));
export const WEEKDAYS_SHORT = sevenDays.map(formatter({ weekday: 'short' }));
/** Monday is 0. */
export const weekday = (day: Date) => (day.getDay() + 6) % 7;

/** The first of a month, from '2026-03'. */
export const monthOf = (month: string) => parseDay(month);
/** The day as the API writes it: '2026-03-14'. */
export const isoDay = (day: Date) => {
  const two = (n: number) => String(n).padStart(2, '0');
  return `${day.getFullYear()}-${two(day.getMonth() + 1)}-${two(day.getDate())}`;
};

export const hoursOf = (seconds: number | null | undefined) => (Number(seconds) || 0) / 3600;
/** An hour of the day: "21:00". */
export const onTheHour = (hour: number) => `${String(hour).padStart(2, '0')}:00`;

const whole = new Intl.NumberFormat(lang(), { maximumFractionDigits: 0 });
/** A few are written with a tenth, many without: "8.5", "312". */
export const rounded = (n: number, many = n >= 10) => (many ? whole : upToOneDecimal).format(n);

const plurals = new Intl.PluralRules(lang());
/** Which form of a plural text goes with `n`, for one whose number is drawn its own way: counted up, or in an accent. */
export const pluralOf = (n: number) => plurals.select(n);

/** Where the largest is; the first of them, if several are. */
export const indexOfMax = (values: number[]) => values.indexOf(Math.max(...values));

/** Every day of some months that follow each other. */
export function daysOf(months: { month: string }[]): Date[] {
  if (!months.length) return [];
  const last = monthOf(months[months.length - 1]!.month);
  const end = new Date(last.getFullYear(), last.getMonth() + 1, 0);
  const days: Date[] = [];
  for (const day = monthOf(months[0]!.month); day <= end; day.setDate(day.getDate() + 1)) days.push(new Date(day));
  return days;
}
