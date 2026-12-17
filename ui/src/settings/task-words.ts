// FinStats' own jobs in words: what each is called and does, when it runs, and how it last went. The server holds every
// rule (`schedule.rs`); this only says it.

import { clockTime, timeFormatChoice } from '@/lib/format';
import { lang, t } from '@/lib/i18n';
import { isRunning, type Task, type Trigger } from './common';

const MINUTE = 60,
  HOUR = 3600,
  DAY = 86400;

// ---------------------------------------------------------------- the jobs

export const GROUPS = ['jellyfin', 'arr', 'finstats'] as const;

export interface Job {
  id: string;
  group: (typeof GROUPS)[number];
  name: string;
  /** What it does, in a line. */
  what: string;
  /** The feature it belongs to; without that it is not listed. */
  feature?: string;
}

const job = (id: string, group: Job['group'], feature?: string): Job => ({
  id,
  group,
  feature,
  name: t(`settings.tasks.task.${id}.name`),
  what: t(`settings.tasks.task.${id}.what`),
});

/** In the order they are listed. */
export const JOBS: Job[] = [
  job('sync_users', 'jellyfin'),
  job('sync_libraries', 'jellyfin'),
  job('sync_changes', 'jellyfin'),
  job('sync_userdata', 'jellyfin'),
  job('sync_events', 'jellyfin'),
  job('sync_server', 'jellyfin'),
  job('people_images', 'jellyfin'),
  job('sync_upcoming', 'arr', 'upcoming'),
  job('sync_grabs', 'arr'),
  job('sync_requests', 'arr'),
  job('backup', 'finstats'),
  job('geoip', 'finstats'),
  job('import', 'finstats'),
  job('import_streamystats', 'finstats'),
  job('import_tautulli', 'finstats'),
  job('restore', 'finstats'),
];

/** The job by its id, or one by that name alone. */
export const jobOf = (id: string): Pick<Job, 'name' | 'what'> =>
  JOBS.find((known) => known.id === id) ?? { name: id, what: '' };

const IMPORT = { href: '/settings/import', label: t('settings.sections.import.label') };
const STARTED_FROM: Record<string, { href: string; label: string }> = {
  import: IMPORT,
  import_streamystats: IMPORT,
  import_tautulli: IMPORT,
  restore: { href: '/settings/backups#restore', label: t('settings.sections.backups.label') },
};
/** Where a job that runs on an upload is started. */
export const startedFrom = (id: string) => STARTED_FROM[id] ?? { href: '/settings', label: t('nav.settings') };

// Jobs whose schedule only an administrator changes (the server's `ADMIN_SCHEDULES`): the users read carries Jellyfin's
// disables to FinStats, the activity log its sign-ins, and the backups are the administrator's own.
export const ADMIN_SCHEDULES = ['sync_users', 'sync_events', 'backup'];

// ---------------------------------------------------------------- times

const weekday = new Intl.DateTimeFormat(lang(), { weekday: 'long', timeZone: 'UTC' });
/** The days of the week, Sunday first, as a trigger counts them. */
export const DAYS = Array.from({ length: 7 }, (_, i) => weekday.format(new Date(Date.UTC(2000, 0, 2 + i))));

/** How often a job may be set to run. */
export const INTERVALS = [
  5 * MINUTE,
  15 * MINUTE,
  30 * MINUTE,
  45 * MINUTE,
  HOUR,
  2 * HOUR,
  3 * HOUR,
  4 * HOUR,
  6 * HOUR,
  8 * HOUR,
  12 * HOUR,
  DAY,
  2 * DAY,
  3 * DAY,
  7 * DAY,
  14 * DAY,
  30 * DAY,
];

const minutes = (count: number) => t('settings.tasks.spoken.minutes', { count: Math.round(count) });
const hours = (count: number) => t('settings.tasks.spoken.hours', { count: Math.round(count) });
const days = (count: number) => t('settings.tasks.spoken.days', { count: Math.round(count) });

/** A length of time as a sentence says it: "6 minutes", "2 hours", "under a minute". */
function spoken(seconds: number): string {
  const s = Math.max(0, Math.round(seconds));
  if (s < MINUTE) return t('settings.tasks.spoken.under_minute');
  if (s < HOUR) return minutes(s / MINUTE);
  return s < 2 * DAY ? hours(s / HOUR) : days(s / DAY);
}

/** An exact length in its largest whole unit: "15 minutes", "1 hour", "7 days". */
export function amount(seconds: number): string {
  if (seconds % DAY === 0) return days(seconds / DAY);
  return limitWords(seconds);
}
/** A time limit, which is said in hours however long: "48 hours". */
export const limitWords = (seconds: number) =>
  seconds % HOUR === 0 ? hours(seconds / HOUR) : minutes(seconds / MINUTE);

/** "Every 15 minutes", "Every hour", "Every 7 days". */
function every(seconds: number): string {
  if (seconds % DAY === 0)
    return seconds === DAY ? t('settings.tasks.every.day') : t('settings.tasks.every.days', { count: seconds / DAY });
  if (seconds % HOUR === 0)
    return seconds === HOUR
      ? t('settings.tasks.every.hour')
      : t('settings.tasks.every.hours', { count: seconds / HOUR });
  const count = Math.round(seconds / MINUTE);
  return count === 1 ? t('settings.tasks.every.minute') : t('settings.tasks.every.minutes', { count });
}

const clock = new Intl.DateTimeFormat(lang(), { hour: 'numeric', minute: '2-digit', timeZone: 'UTC' });
/** A minute of the day as the reader's clock writes it: "3:00 AM", "03:00". */
export const timeWords = (minute: number) =>
  timeFormatChoice()
    ? clockTime(new Date(2000, 0, 1, 0, minute))
    : clock.format(new Date(Date.UTC(2000, 0, 1, 0, minute)));

// ---------------------------------------------------------------- when it runs, and how it went

/** One trigger, the way Jellyfin lists them. */
export function triggerWords(trigger: Trigger): string {
  const { type, at_min = 0, day = 0, every_s = 0 } = trigger;
  switch (type) {
    case 'daily':
      return t('settings.tasks.trigger.daily_at', { time: timeWords(at_min) });
    case 'weekly':
      return t('settings.tasks.trigger.weekly_at', { day: DAYS[day], time: timeWords(at_min) });
    case 'interval':
      return every(every_s);
    case 'startup':
      return t('settings.tasks.trigger.startup');
    case 'after_scan':
      return t('settings.tasks.trigger.after_scan');
    default:
      return type;
  }
}

const now = () => Date.now() / 1000;
const ago = (at: number) =>
  now() - at < MINUTE ? t('settings.tasks.ago_under') : t('settings.tasks.ago', { time: spoken(now() - at) });

/** How a job last went, in one sentence: "Last ran 38 minutes ago, taking 6 minutes." */
export function lastRun(task: Task): string {
  const { state, started_at, finished_at } = task;
  if (isRunning(task)) return t('settings.tasks.running');
  if (!finished_at) return t('settings.tasks.not_run');
  const when = ago(finished_at);
  const failed = state === 'error';
  if (!started_at) return failed ? t('settings.tasks.failed', { when }) : t('settings.tasks.last_ran', { when });
  const took = spoken(finished_at - started_at);
  return failed
    ? t('settings.tasks.failed_taking', { when, took })
    : t('settings.tasks.last_ran_taking', { when, took });
}

/** When it runs next: "Next in 2 hours"; null for a job nothing can schedule. */
export function nextRun({ schedulable, triggers, next_at }: Task): string | null {
  if (!schedulable) return null;
  if (!triggers.length) return t('settings.tasks.only_by_hand');
  if (!next_at) return triggers.map(triggerWords).join(' · ');
  const left = next_at - now();
  return left < MINUTE ? t('settings.tasks.next_within_minute') : t('settings.tasks.next_in', { time: spoken(left) });
}

/** Two triggers that say the same. */
export const sameTrigger = (a: Trigger, b: Trigger) =>
  triggerWords(a) === triggerWords(b) && (a.limit_s || null) === (b.limit_s || null);

/** The time zone a trigger's time of day is in. */
export const zoneWords = (zone: string | null | undefined) =>
  zone ? t('settings.tasks.zone', { zone }) : t('settings.tasks.zone_unknown');
