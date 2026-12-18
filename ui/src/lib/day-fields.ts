// Fields for a day, in the format this person chose for their days (Settings, Appearance).

import { fullYear } from '@/components/ui/date-picker.plan';
import { calendarDate, dateFormatChoice, parseDay } from './format';

const pad = (part: string) => part.padStart(2, '0');

/** A day typed in `format`, the way this person has chosen to write days, as YYYY-MM-DD; null for anything else, which the
 *  field reads in its own ways. Those take 03/04 for the 3rd of April, as this one must not for whoever writes the month
 *  first. A year of two digits is the nearest to `thisYear` that ends in them, as the field reads one. */
export function dayAsWritten(text: string, format: string, thisYear = new Date().getFullYear()): string | null {
  const typed = /^(\d{1,4})[./-](\d{1,2})[./-](\d{1,4})$/.exec(text.trim());
  if (!format || !typed) return null;
  const { yyyy = '', mm = '', dd = '' } = Object.fromEntries(format.split(/[./-]/).map((part, i) => [part, typed[i + 1]!]));
  if (!(yyyy.length === 4 || yyyy.length === 2) || dd.length > 2) return null;
  return `${fullYear(yyyy, thisYear)}-${pad(mm)}-${pad(dd)}`;
}

/** How FinUI's date fields write a day and read one, to spread into them; nothing where no format is chosen, and they do as
 *  the language does. */
export function daysAsChosen() {
  const format = dateFormatChoice();
  if (!format) return {};
  return {
    format: (day: string) => calendarDate(parseDay(day)),
    parse: (text: string) => dayAsWritten(text, format),
  };
}
