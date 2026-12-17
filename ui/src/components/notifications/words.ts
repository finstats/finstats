// What a destination can be and be told of, and the words for it: the catalogue's for what it knows, else the server's
// own (a channel or a kind of event added since).

import { t } from '@/lib/i18n';

/** A field only some channels ask for: the mailbox a letter is from. */
export interface Extra {
  key: string;
  label: string;
  help: string;
  example: string;
  required?: boolean;
}

/** Somewhere a message can go: Discord, ntfy, a mailbox. */
export interface Channel {
  key: string;
  label: string;
  what: string;
  example: string;
  /** FinStats knows its address, so none is asked for. */
  fixed_url?: string | null;
  needs_topic?: boolean;
  topic_label?: string;
  topic_help?: string;
  topic_example?: string;
  secret_label?: string | null;
  secret_required?: boolean;
  extras?: Extra[];
}

/** A kind of thing a message can be about. */
export interface EventKind {
  key: string;
  label: string;
  what: string;
  group: string;
  /** Only ever somebody's own (their watchlist), so no destination of the server's is sent it. */
  own_only?: boolean;
}

export interface Catalogue {
  channels: Channel[];
  events: EventKind[];
  groups: { key: string; label: string }[];
  severities: string[];
}

/** One place messages are sent. Its address is write-only, like a key: a webhook's carries its own token. */
export interface Destination {
  id: number;
  kind: string;
  label: string;
  name: string;
  /** What may be said of its address: the host, and the start of a topic. */
  shown: string;
  scope: 'server' | 'me';
  owner_id?: string | null;
  owner_name?: string | null;
  events: string[];
  enabled: boolean;
  has_secret: boolean;
  topic?: string | null;
  /** There is one, and it is not this reader's to see. */
  topic_hidden?: boolean;
  options?: Record<string, string> | null;
  min_severity: string;
  with_addresses: boolean;
  accept_invalid_certs: boolean;
  last_ok_at?: number | null;
  last_error?: string | null;
}

const CHANNELS = ['discord', 'telegram', 'slack', 'email', 'ntfy', 'gotify', 'pushover', 'pushbullet', 'webhook'];
const EVENTS = [
  'travel',
  'new_country',
  'failed_sign_ins',
  'task_failed',
  'backup_failed',
  'service_down',
  'service_back',
  'new_items',
  'request_available',
  'play_started',
  'play_stopped',
  'recap_ready',
  'watchlist_available',
  'test',
];
const GROUPS = ['security', 'housekeeping', 'library', 'playback'];
const EXTRAS = ['from', 'username'];
const SEVERITIES = ['info', 'warn', 'alert'];
/** The channels whose address needs more said about it than "post here", and those whose token does. */
const ADDRESS_HELP = ['discord', 'slack', 'email'];
const SECRET_HELP = ['webhook', 'ntfy', 'gotify', 'telegram', 'pushover', 'pushbullet', 'email'];

export const channelName = (key: string, label: string) =>
  CHANNELS.includes(key) ? t(`notifications.channel.${key}.label`) : label;
/** What a channel says of itself; nothing where the server says nothing either. */
export const channelSaid = (channel: Channel, field: 'what' | 'topic_label' | 'topic_help' | 'secret_label') =>
  channel[field] && CHANNELS.includes(channel.key)
    ? t(`notifications.channel.${channel.key}.${field}`)
    : (channel[field] ?? undefined);
export const eventSaid = ({ key, ...event }: Pick<EventKind, 'key' | 'label' | 'what'>, field: 'label' | 'what') =>
  EVENTS.includes(key) ? t(`notifications.event.${key}.${field}`) : event[field];
export const groupName = ({ key, label }: Catalogue['groups'][number]) =>
  GROUPS.includes(key) ? t(`notifications.group.${key}`) : label;
export const extraSaid = (extra: Extra, field: 'label' | 'help') =>
  EXTRAS.includes(extra.key) ? t(`notifications.extra.${extra.key}.${field}`) : extra[field];
export const severityName = (severity: string) =>
  SEVERITIES.includes(severity) ? t(`notifications.severity.${severity}`) : severity;

export const addressHelp = ({ key, example }: Channel) =>
  ADDRESS_HELP.includes(key)
    ? t(`notifications.address_help.${key}`)
    : t('notifications.address_help_any', { example });
export const secretHelp = ({ key }: Channel) =>
  SECRET_HELP.includes(key) ? t(`notifications.secret_help.${key}`) : '';

const enter = (what: string | null | undefined) => t('notifications.enter_value', { what: (what ?? '').toLowerCase() });
export const topicMissing = ({ key, topic_label }: Channel) =>
  CHANNELS.includes(key) ? t(`notifications.channel.${key}.topic_missing`) : enter(topic_label);
export const secretMissing = ({ key, secret_label }: Channel) =>
  CHANNELS.includes(key)
    ? t(`notifications.channel.${key}.secret_missing`)
    : t('notifications.enter_value', { what: secret_label });
export const extraMissing = ({ key, label }: Extra) =>
  EXTRAS.includes(key) ? t(`notifications.extra.${key}.missing`) : enter(label);

/** The field of the form a refusal is about: the one the server names, else the one its words speak of; null when it is
 *  about none. The fields beside `url`, `topic` and `secret` are the channel's extras, by their own names. */
export function fieldOf(
  { field, message, status }: { field: string | null; message: string; status: number },
  channel: Channel,
): string | null {
  const extras = channel.extras ?? [];
  if (field && (['url', 'topic', 'secret'].includes(field) || extras.some((extra) => extra.key === field)))
    return field;

  const speaksOf = (label: string | undefined) => !!label && message.toLowerCase().includes(label.toLowerCase());
  const extra = extras.find(({ label }) => speaksOf(label));
  if (extra) return extra.key;
  if ((channel.needs_topic && speaksOf(channel.topic_label)) || /topic|chat|mailbox/i.test(message)) return 'topic';
  if (/token|key/i.test(message)) return 'secret';
  return status === 400 ? 'url' : null;
}
