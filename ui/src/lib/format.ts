// How FinStats writes a number, a length of time, a size and a date, in the language and the formats this browser chose.

import { t, lang } from './i18n';
import { store } from './store';
import { DATE_FORMATS, TIME_FORMATS, writeDate, writeTime } from './when';

export { num, initials } from '@/finui/format';

/** A number as the API gives one: it may be missing. */
type Figure = number | string | null | undefined;
/** A moment, in seconds since 1970. */
type Stamp = number | null | undefined;
const whole = (seconds: Figure) => Math.max(0, Math.round(Number(seconds) || 0));

// Every formatter writes in the language this page reads in (i18n.tsx has put it in use before any module runs), the
// way num() prints numbers and tables read them back.
const nf = new Intl.NumberFormat(lang());
/** 7 → "7.0", in the language in use. */
export const oneDecimal = new Intl.NumberFormat(lang(), { minimumFractionDigits: 1, maximumFractionDigits: 1 });

export function compact(count: Figure): string {
  const n = Number(count) || 0;
  const abs = Math.abs(n);
  if (abs < 10000) return nf.format(Math.round(n));
  if (abs < 1e6) return trim1(n / 1e3) + 'K';
  if (abs < 1e9) return trim1(n / 1e6) + 'M';
  return trim1(n / 1e9) + 'B';
}
/** 7 → "7", 7.25 → "7.3". */
export const upToOneDecimal = new Intl.NumberFormat(lang(), { maximumFractionDigits: 1 });
const trim1 = (x: number) => (Math.abs(x) >= 100 ? String(Math.round(x)) : upToOneDecimal.format(x));

/** 3h 12m · 48m · 2d 4h · 35s (en), 3 t 12 min (nb) */
export function duration(seconds: Figure): string {
  const sec = whole(seconds);
  const u = (unit: string, count: number) => t(`units.${unit}`, { count });
  if (sec < 60) return u('seconds', sec);
  const m = Math.floor(sec / 60);
  if (m < 60) return u('minutes', m);
  const hh = Math.floor(m / 60);
  if (hh < 48) return u('hours', hh) + (m % 60 ? ' ' + u('minutes', m % 60) : '');
  const d = Math.floor(hh / 24);
  return u('days', d) + (hh % 24 ? ' ' + u('hours', hh % 24) : '');
}

export function durationExact(seconds: Figure): string {
  const sec = whole(seconds);
  const hh = Math.floor(sec / 3600), m = Math.floor((sec % 3600) / 60), ss = sec % 60;
  return t('units.exact', { hours: hh, minutes: m, seconds: ss });
}

/** h:mm:ss clock for playback positions */
export function clock(seconds: Figure): string {
  const sec = whole(seconds);
  const hh = Math.floor(sec / 3600), m = Math.floor((sec % 3600) / 60), ss = sec % 60;
  const p = (x: number) => String(x).padStart(2, '0');
  return hh ? `${hh}:${p(m)}:${p(ss)}` : `${m}:${p(ss)}`;
}

export function bytes(size: Figure): string {
  let n = Number(size) || 0;
  if (n < 1024) return n + ' B';
  const u = ['KB', 'MB', 'GB', 'TB', 'PB'];
  let i = -1;
  do { n /= 1024; i++; } while (n >= 1024 && i < u.length - 1);
  return (n >= 100 ? nf.format(Math.round(n)) : oneDecimal.format(n)) + ' ' + u[i];
}

export function bitrate(rate: Figure): string {
  const bps = Number(rate) || 0;
  if (!bps) return '–';
  return bps >= 1e6 ? oneDecimal.format(bps / 1e6) + ' Mbps' : nf.format(Math.round(bps / 1e3)) + ' kbps';
}

const dtf = new Intl.DateTimeFormat(lang(), { dateStyle: 'medium', timeStyle: 'short' });
const dayf = new Intl.DateTimeFormat(lang(), { month: 'short', day: 'numeric' });
const dayfy = new Intl.DateTimeFormat(lang(), { month: 'short', day: 'numeric', year: 'numeric' });
const weekdayf = new Intl.DateTimeFormat(lang(), { weekday: 'short', month: 'short', day: 'numeric', year: 'numeric' });

// ---- the date and time formats this browser chose (Settings → Appearance), read once a visit; nothing stored is the
// language's own way, which is what every formatter here writes then, exactly as before a format could be chosen.
const DATE_KEY = 'finstats.dateFormat', TIME_KEY = 'finstats.timeFormat';
let formats: { date: string | null; time: string | null } | null = null;
const offered = (key: string, among: string[]) => { const v = store.get(key); return v && among.includes(v) ? v : null; };
const chosen = () => (formats ??= { date: offered(DATE_KEY, DATE_FORMATS), time: offered(TIME_KEY, TIME_FORMATS) });
export const dateFormatChoice = () => chosen().date || '';
export const timeFormatChoice = () => chosen().time || '';
/** Keep a format ('' is the language's own way); the page is read again in it. */
export function setFormats({ date = dateFormatChoice(), time = timeFormatChoice() } = {}, reload = true) {
  if (date) store.set(DATE_KEY, date); else store.remove(DATE_KEY);
  if (time) store.set(TIME_KEY, time); else store.remove(TIME_KEY);
  formats = null;
  if (reload) location.reload();
}
const ampm = () => ({ am: t('time.am'), pm: t('time.pm') });
const hm = new Intl.DateTimeFormat(lang(), { hour: '2-digit', minute: '2-digit', hour12: false });
/** A time of day in the chosen format, or as `fallback` (the place's own Intl formatter) writes it. */
export const clockTime = (d: Date, fallback = hm, { seconds = false } = {}) => writeTime(d, chosen().time, ampm(), { seconds }) ?? fallback.format(d);
/** A day with its year in the chosen format, or as `fallback` writes it ("Sep 1, 2026"). */
export const calendarDate = (d: Date, fallback = dayfy) => writeDate(d, chosen().date) ?? fallback.format(d);
/** What a format reads like, for the choices in Settings and the welcome. */
export const dateExample = (format: string | null) => writeDate(new Date(2026, 0, 31), format) ?? dayfy.format(new Date(2026, 0, 31));
export const timeExample = (format: string | null) => {
  const at = (hh: number, mm: number) => new Date(2026, 0, 31, hh, mm);
  return format ? `${writeTime(at(1, 1), format, ampm())} – ${writeTime(at(23, 59), format, ampm())}` : `${hm.format(at(1, 1))} – ${hm.format(at(23, 59))}`;
};

export const dateTime = (ts: Stamp) => {
  if (!ts) return '–';
  const d = new Date(ts * 1000);
  return chosen().date || chosen().time ? `${calendarDate(d)} ${clockTime(d)}` : dtf.format(d);
};
/** The day of a moment, with its year: "Sep 1, 2026". */
export const dateOnly = (ts: Stamp) => (ts ? calendarDate(new Date(ts * 1000)) : '–');

export function relTime(ts: Stamp): string {
  if (!ts) return t('time.never');
  const d = Date.now() / 1000 - ts;
  if (d < 45) return t('time.just_now');
  if (d < 3600) return t('time.minutes_ago', { count: Math.round(d / 60) });
  if (d < 86400) return t('time.hours_ago', { count: Math.round(d / 3600) });
  if (d < 86400 * 30) return t('time.days_ago', { count: Math.round(d / 86400) });
  if (d < 86400 * 365) return t('time.months_ago', { count: Math.round(d / (86400 * 30)) });
  return t('time.years_ago', { count: Math.round(d / (86400 * 365)) });
}

/** "in 6 days": `relTime` only looks backwards. */
export function untilText(ts: Stamp): string {
  if (!ts) return '';
  const s = ts - Date.now() / 1000;
  if (s <= 0) return t('time.due_now');
  if (s <= 90) return t('time.within_minutes');
  if (s < 3600) return t('time.in_minutes', { count: Math.round(s / 60) });
  if (s < 86400 * 1.5) return t('time.in_hours', { count: Math.round(s / 3600) });
  return t('time.in_days', { count: Math.round(s / 86400) });
}

/** A compact absolute timestamp: "19 Sep, 14:04", with the year once it is not this year. */
export function shortStamp(ts: Stamp): string {
  if (!ts) return '';
  const d = new Date(ts * 1000);
  const sameYear = d.getFullYear() === new Date().getFullYear();
  if (chosen().date || chosen().time) {
    const day = chosen().date ? calendarDate(d) : d.toLocaleDateString(lang(), { day: 'numeric', month: 'short', year: sameYear ? undefined : 'numeric' });
    return `${day} ${clockTime(d)}`;
  }
  return d.toLocaleString(lang(), { day: 'numeric', month: 'short', year: sameYear ? undefined : 'numeric', hour: '2-digit', minute: '2-digit', hour12: false });
}

/** 'YYYY-MM-DD' → local Date (no TZ shifting) */
export function parseDay(str: string): Date {
  const [y, m, d] = String(str).split('-').map(Number);
  return new Date(y!, (m || 1) - 1, d || 1);
}
export const dayLabel = (str: string) => dayf.format(parseDay(str));
export const dayLabelLong = (str: string) => weekdayf.format(parseDay(str));
export const dayLabelYear = (str: string) => calendarDate(parseDay(str));

const pctf = [0, 1, 2].map((d) => new Intl.NumberFormat(lang(), { style: 'percent', minimumFractionDigits: d, maximumFractionDigits: d }));
export const pct = (x: number | null | undefined, digits = 0) => (x == null ? '–' : (pctf[digits] || new Intl.NumberFormat(lang(), { style: 'percent', minimumFractionDigits: digits, maximumFractionDigits: digits })).format(x));

/** Where a play came from, by the `source` the server gives it: FinStats itself, or a tracker it imports from. One list
 *  for every page, so a tracker added to FinStats is not missing from one of them. */
export const TRACKERS: Record<string, string> = { live: 'FinStats', jellystat: 'Jellystat', streamystats: 'Streamystats', tautulli: 'Tautulli' };


export function episodeCode(season: number | null | undefined, episode: number | null | undefined): string {
  if (season == null && episode == null) return '';
  const p = (x: number) => String(x).padStart(2, '0');
  return (season != null ? 'S' + p(season) : '') + (episode != null ? 'E' + p(episode) : '');
}

// Jellyfin reports ISO 639-2 codes, and for some languages the "bibliographic" one (ger, fre) that browsers do not know.
const LANG_B: Record<string, string> = { ger: 'deu', fre: 'fra', chi: 'zho', dut: 'nld', cze: 'ces', gre: 'ell', rum: 'ron', per: 'fas', slo: 'slk', ice: 'isl', mac: 'mkd',
  may: 'msa', alb: 'sqi', arm: 'hye', baq: 'eus', bur: 'mya', geo: 'kat', tib: 'bod', wel: 'cym' };
let langNames: Intl.DisplayNames | null | undefined;
/** "jpn" → "Japanese" ("japansk" in Norwegian). An unknown code is shown as it is; a track without a language is "Unknown". */
export function languageName(code: string | null | undefined): string {
  const c = String(code || '').trim().toLowerCase();
  if (!c || c === 'und' || c === 'unk' || c === 'zxx' || c === 'mis') return t('common.unknown');
  if (c === 'other') return t('common.other');
  try {
    if (langNames === undefined) langNames = typeof Intl.DisplayNames === 'function' ? new Intl.DisplayNames([lang()], { type: 'language', fallback: 'none' }) : null;
    const name = langNames && langNames.of(LANG_B[c] || c);
    if (name) return name;
  } catch { /* not a well-formed code */ }
  return c.toUpperCase();
}

export const METHOD_LABEL: Record<string, string> = { DirectPlay: t('play_method.DirectPlay'), DirectStream: t('play_method.DirectStream'), Transcode: t('play_method.Transcode') };
export const methodLabel = (m: string | null | undefined) => METHOD_LABEL[m ?? ''] || m || t('common.unknown');

/** "ContainerNotSupported" → "Container not supported" */
export function humanize(str: string | null | undefined): string {
  const sp = String(str || '').replace(/([a-z0-9])([A-Z])/g, '$1 $2').replace(/_/g, ' ');
  return sp.charAt(0).toUpperCase() + sp.slice(1).toLowerCase();
}

/** External links come from the API: only https: is ever rendered as a link. */
export function safeHttps(url: string | null | undefined): string | null {
  try { const u = new URL(String(url)); return u.protocol === 'https:' ? u.href : null; } catch { return null; }
}

/** Time of day, for timelines: 21:04:12 */
const timef = new Intl.DateTimeFormat(lang(), { hour: '2-digit', minute: '2-digit', second: '2-digit', hour12: false });
export const timeOfDay = (ts: Stamp) => (ts ? clockTime(new Date(ts * 1000), timef, { seconds: true }) : '–');

export function debounce<A extends unknown[]>(fn: (...a: A) => void, ms: number) {
  let t: ReturnType<typeof setTimeout> | undefined;
  const d = (...a: A) => { clearTimeout(t); t = setTimeout(() => fn(...a), ms); };
  d.cancel = () => clearTimeout(t);
  return d;
}
