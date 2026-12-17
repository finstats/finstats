// What an entry of the audit log was about, in one line of words.

import { dateTime } from '@/lib/format';
import { t } from '@/lib/i18n';
import type { Stamp } from '@/lib/types';

export interface AuditEntry {
  id: number;
  at: Stamp;
  kind: string;
  outcome?: string | null;
  user_id?: string | null;
  /** With no `user_id`, the name somebody typed. */
  user_name?: string | null;
  has_image?: boolean;
  /** What it was done to. */
  target?: string | null;
  /** What each kind keeps of its own. */
  detail?: Record<string, any> | null;
  key_name?: string | null;
  ip?: string | null;
}

type Part = string | number | false | null | undefined;
interface Change { key: string; from: unknown; to: unknown }

const nothing = () => t('pages.audit.detail.nothing');
const listed = (values: string[] | null | undefined) => (values ?? []).join(', ');
const isEmpty = (value: unknown) => value == null || (Array.isArray(value) && !value.length);

/** A value a key was given, as it is read: whose data in words, a time as one, a list without its brackets. */
function keyValue(key: string, value: unknown): string {
  if (key === 'people') return t(value === 'everyone' ? 'pages.audit.detail.key_everyone' : 'pages.audit.detail.key_me');
  if (isEmpty(value)) return nothing();
  if (key.endsWith('_at')) return dateTime(value as Stamp);
  return Array.isArray(value) ? value.join(', ') : String(value);
}

type Say = (detail: Record<string, any>, entry: AuditEntry) => Part[];

const target: Say = (_, entry) => [entry.target];
const signIn: Say = (d) => [d.via === 'quick_connect' && t('pages.audit.detail.quick_connect')];
const key: Say = (d, entry) => [d.name || t('pages.audit.detail.key', { id: entry.target })];
const service: Say = (d) => [`${d.name} (${d.kind})`, d.moved && t('pages.audit.detail.moved')];
const destination: Say = (d) => [
  t(d.owner === 'own' ? 'pages.audit.detail.target_personal' : 'pages.audit.detail.target_server', {
    name: d.name,
    channel: d.channel,
  }),
];
const play: Say = (d) => [
  t('pages.audit.detail.title_by', { title: d.title || '', user: d.user || '' }),
  d.started_at && dateTime(d.started_at),
];
const profile: Say = (d) => {
  const shown = Object.entries(d.sections || {}).filter(([, on]) => on).map(([section]) => section);
  return [listed(shown) || t('pages.audit.detail.no_sections')];
};

/** The kinds that have something to add to their name. */
const DETAILS: Record<string, Say> = {
  sign_in: signIn,
  sign_in_refused: signIn,

  setting_changed: (d) => (d.changed || []).map((c: Change) => `${c.key}: ${JSON.stringify(c.from)} → ${JSON.stringify(c.to)}`),
  permissions_changed: (d, { target }) => {
    const permissions = listed(d.permissions) || nothing();
    return [target === 'defaults'
      ? t('pages.audit.detail.permissions_everyone', { permissions })
      : t('pages.audit.detail.permissions_user', { user: target || '', permissions })];
  },

  // A key made before permissions (2.5.0) was written down with its scope, `full` or `calendar`.
  key_created: (d) => [
    d.name,
    d.scope || listed(d.permissions),
    d.people && keyValue('people', d.people),
    d.expires_at && t('pages.audit.detail.expires', { when: dateTime(d.expires_at) }),
  ],
  key_changed: (d) => [
    d.name,
    ...(d.changed || []).map((c: Change) => `${c.key}: ${keyValue(c.key, c.from)} → ${keyValue(c.key, c.to)}`),
  ],
  key_revoked: key,
  key_rolled: key,
  key_refused: key,
  key_used: (_, entry) => [t('pages.audit.detail.key', { id: entry.target })],

  service_added: service,
  service_changed: service,
  service_removed: service,
  target_added: destination,
  target_changed: destination,
  target_removed: destination,

  backup_made: (d, entry) => [
    d.trigger === 'schedule' ? t('pages.audit.detail.by_schedule') : t('pages.audit.detail.on_request'),
    entry.target,
    d.plays != null && t('terms.play', { count: d.plays }),
    d.error,
  ],
  backup_restored: (d, entry) => [
    entry.target,
    d.plays_imported != null && t('pages.audit.detail.plays_restored', { count: d.plays_imported, skipped: d.plays_skipped }),
    d.settings_restored && t('pages.audit.detail.settings_too'),
    d.error,
  ],
  backup_deleted: target,
  backup_undeleted: target,
  backup_downloaded: target,

  task_run: target,
  task_schedule_changed: target,
  import_started: target,
  import_finished: (d, entry) => [
    entry.target,
    d.plays_imported != null && t('pages.audit.detail.plays_imported', { count: d.plays_imported, skipped: d.plays_skipped }),
    d.error,
  ],

  play_deleted: play,
  play_undeleted: play,
  plays_deleted: (d) => [t('terms.play', { count: d.count || 0 })],
  trash_purged: (d) => [
    t('pages.audit.detail.purged', {
      plays: t('terms.play', { count: d.plays || 0 }),
      backups: t('pages.audit.detail.backups', { count: d.backups || 0 }),
    }),
  ],
  title_located: (d) => [t('pages.audit.detail.plays_moved', { count: d.plays || 0 })],

  alert_resolved: (d, entry) => [
    entry.target === 'all'
      ? t('pages.audit.detail.alerts', { count: d.resolved || 0 })
      : t('pages.audit.detail.alert', { id: entry.target }),
    d.muted && t('pages.audit.detail.muted'),
  ],
  alert_reopened: (_, entry) => [t('pages.audit.detail.alert', { id: entry.target })],
  finding_dismissed: (d, entry) => [entry.target, d.note],
  finding_undismissed: target,

  profile_published: profile,
  profile_changed: profile,
  profile_unpublished: target,
  profile_link_reset: target,
  appearance_changed: (d) => [
    d.finui_preset ? t('pages.audit.detail.preset', { code: d.finui_preset }) : t('pages.audit.detail.as_it_ships'),
  ],
};

export const detailOf = (entry: AuditEntry): string =>
  (DETAILS[entry.kind]?.(entry.detail || {}, entry) ?? []).filter(Boolean).join(' · ');
