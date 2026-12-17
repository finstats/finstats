// An API key in words: what the list, the form and its summary all say about one. The names and the sentences of the
// permissions are the server's (`GET /keys/permissions`), already in the reader's language.

import { dateOnly, dateTime, untilText } from '@/lib/format';
import { t } from '@/lib/i18n';
import { me } from '@/lib/state';

export type Level = 'read' | 'edit';
export type People = 'me' | 'everyone';

/** What a key may do, whose data, and from where: what of it can be carried elsewhere. */
export interface KeyDefinition {
  name: string;
  /** Each a group and a level: "activity:read". */
  permissions: string[];
  people: People;
  ip_allow: string[];
  ip_deny: string[];
}
/** What the server is sent to make a key, or to change one. */
export interface KeyBody extends KeyDefinition {
  starts_at: number | null;
  expires_at: number | null;
}
export interface ApiKey extends KeyBody {
  id: number;
  user_id: string;
  user_name: string;
  has_image?: boolean;
  mine: boolean;
  created_at: number;
  last_used_at?: number | null;
  last_used_ip?: string | null;
  /** The permissions its maker no longer holds, and `everyone` when they may no longer see everybody's data. */
  lost?: string[];
}
/** A key with its secret, which the server says once: when it is made or rolled. */
export type FreshKey = ApiKey & { key: string };

// ---------------------------------------------------------------- what FinStats can be told to open

interface PermissionLevel {
  permission: string;
  level: Level;
  /** What it opens, in a sentence. */
  what: string;
  /** This person may give it to a key. */
  grantable: boolean;
  /** It is about the whole server, so it takes a key for everybody's data. */
  everyone?: boolean;
}
export interface Group {
  key: string;
  label: string;
  area: string;
  levels: PermissionLevel[];
}
export interface Template {
  key: string;
  label: string;
  what: string;
  permissions: string[];
  people: People;
}
/** A template of one's own. */
export interface SavedTemplate {
  id: number;
  name: string;
  permissions: string[];
  people: People;
}
/** `GET /keys/permissions`. */
export interface PermissionsAnswer {
  areas: { key: string; label: string }[];
  groups: Group[];
  templates: Template[];
  saved?: SavedTemplate[];
  may_everyone: boolean;
}

// The server's own words for the two levels, as its refusals say them (`Activity: Read`).
export const levelWord = (level: string) =>
  level === 'edit' ? t('server.grants.level.edit') : t('server.grants.level.read');
const split = (permission: string) => permission.split(':') as [group: string, level: string];

/** The permissions by name. */
export type Catalogue = ReturnType<typeof readCatalogue>;
export function readCatalogue({ areas, groups, templates, saved = [], may_everyone }: PermissionsAnswer) {
  const byKey = new Map(groups.map((group) => [group.key, group]));
  const order = groups.map((group) => group.key);

  const groupOf = (permission: string) => byKey.get(split(permission)[0]);
  const levelOf = (permission: string) => groupOf(permission)?.levels.find((level) => level.permission === permission);
  /** "Activity: Read". One this page has no words for (a key made by a newer FinStats) is shown as the API writes it. */
  const said = (permission: string) => {
    const group = groupOf(permission);
    return group ? `${group.label}: ${levelWord(split(permission)[1])}` : permission;
  };

  return {
    areas,
    groups,
    templates,
    saved,
    mayEveryone: may_everyone,
    said,
    levelOf,
    group: (key: string | null) => (key ? byKey.get(key) : undefined),
    /** In the order of the selector. */
    sort: (permissions: Iterable<string>) =>
      [...permissions].sort((a, b) => order.indexOf(split(a)[0]) - order.indexOf(split(b)[0])),
    /** What a permission opens, a sentence for each level it holds: Edit is Read and what it adds. */
    opens(permission: string): string[] {
      const levels = groupOf(permission)?.levels ?? [];
      return levels
        .slice(0, levels.findIndex((level) => level.permission === permission) + 1)
        .map((level) => level.what);
    },
    /** The levels of a group this person may give a key. */
    givable: (group: Group | undefined) => group?.levels.filter((level) => level.grantable) ?? [],
    /** What of a template of one's own, or of an import, this person may give a key now: each group once at its highest
     *  level, whose data as far as they may, and what was left out, in words. */
    fit({ permissions, people }: Pick<KeyDefinition, 'permissions' | 'people'>) {
      const levels = new Map<string, string>(),
        left: string[] = [];
      for (const permission of permissions) {
        const [group, level] = split(permission);
        if (!levelOf(permission)?.grantable) left.push(said(permission));
        else if (levels.get(group) !== 'edit') levels.set(group, level);
      }
      return {
        permissions: [...levels].map(([group, level]) => `${group}:${level}`),
        people: people === 'everyone' && may_everyone ? ('everyone' as const) : ('me' as const),
        left,
      };
    },
  };
}

// ---------------------------------------------------------------- one key, said

/** FinStats' address as a calendar or an assistant should have it: the one it is told it has, else the one in use here. */
export const base = () => (me().public_url || location.origin).replace(/\/+$/, '');
export const feedUrl = (key: string) => `${base()}/api/calendar.ics?key=${encodeURIComponent(key)}`;
export const mcpUrl = () => `${base()}/mcp`;

/** The one kind of key that may stand in an address, and for the same reason is never changed into more. */
export const isCalendarAlone = (permissions: string[]) =>
  permissions.length === 1 && permissions[0] === 'calendar:read';

// A browser without a language's lists joins them in English (Chromium and Nynorsk: "Lese, and Server"), so the last word
// of a list is the catalogue's.
export const listed = (items: string[]): string =>
  items.length < 2
    ? items.join('')
    : t('settings.keys.list', { list: items.slice(0, -1).join(', '), last: items.at(-1) });

/** "Activity: Read, Library: Read and 3 more". */
export function opensShort(catalogue: Catalogue, permissions: string[], most = 3): string {
  const words = catalogue.sort(permissions).map(catalogue.said);
  if (words.length <= most + 1) return listed(words);
  return t('settings.keys.opens_more', { list: words.slice(0, most).join(', '), count: words.length - most });
}

/** Whose data, from the reader's side: their own, everybody's, or (another's key) its maker's. A key made for everybody's
 *  by somebody who may no longer see it reads its maker's alone. */
export function whose({ people, lost, mine, user_name }: Pick<KeyDefinition, 'people'> & Partial<ApiKey>): string {
  if (people === 'everyone' && !lost?.includes('everyone')) return t('settings.keys.whose.everyone');
  return mine === false ? t('settings.keys.whose.theirs', { name: user_name }) : t('settings.keys.whose.me');
}

/** Where it may be used from; null for anywhere. */
export function fromWhere({ ip_allow, ip_deny }: Pick<KeyDefinition, 'ip_allow' | 'ip_deny'>): string | null {
  const allow = listed(ip_allow ?? []),
    deny = listed(ip_deny ?? []);
  if (allow && deny) return t('settings.keys.from.both', { allow, deny });
  if (allow) return t('settings.keys.from.allow', { list: allow });
  return deny ? t('settings.keys.from.deny', { list: deny }) : null;
}

/** When it works, as a sentence. */
export function whenWorks({ starts_at, expires_at }: Pick<KeyBody, 'starts_at' | 'expires_at'>): string {
  const from = starts_at && dateOnly(starts_at),
    to = expires_at && dateOnly(expires_at);
  if (from && to) return t('settings.keys.when.between', { from, to });
  if (from) return t('settings.keys.when.from', { from });
  return to ? t('settings.keys.when.until', { to }) : t('settings.keys.when.always');
}

export const hasEnded = ({ expires_at }: ApiKey) => !!expires_at && expires_at <= Date.now() / 1000;
export const hasStarted = ({ starts_at }: ApiKey) => !starts_at || starts_at <= Date.now() / 1000;

export interface Trouble {
  tone: 'critical' | 'warning' | 'info';
  label: string;
  why: string;
}

/** What stands in a key's way now, worst first; nothing for one that does all it says. */
export function troubles(catalogue: Catalogue, key: ApiKey): Trouble[] {
  return [notItsTime(key), lostPermissions(catalogue, key), lostEveryone(key)].filter((trouble) => !!trouble);
}

function notItsTime(key: ApiKey): Trouble | null {
  if (hasEnded(key)) {
    return {
      tone: 'critical',
      label: t('settings.keys.state.expired'),
      why: t('settings.keys.state.expired_why', { when: dateTime(key.expires_at) }),
    };
  }
  if (hasStarted(key)) return null;
  const why = t('settings.keys.state.waiting_why', { when: dateTime(key.starts_at), until: untilText(key.starts_at) });
  return { tone: 'info', label: t('settings.keys.state.waiting'), why };
}

function lostPermissions(
  catalogue: Catalogue,
  { lost = [], permissions, mine, user_name: name }: ApiKey,
): Trouble | null {
  const gone = lost.filter((permission) => permission !== 'everyone');
  if (!gone.length) return null;
  const list = listed(catalogue.sort(gone).map(catalogue.said));
  return {
    tone: 'warning',
    label: gone.length >= permissions.length ? t('settings.keys.state.lost_all') : t('settings.keys.state.lost'),
    why: mine ? t('settings.keys.state.lost_why_me', { list }) : t('settings.keys.state.lost_why_them', { list, name }),
  };
}

function lostEveryone({ lost, mine, user_name: name }: ApiKey): Trouble | null {
  if (!lost?.includes('everyone')) return null;
  return {
    tone: 'warning',
    label: t('settings.keys.state.lost_everyone'),
    why: mine ? t('settings.keys.state.lost_everyone_me') : t('settings.keys.state.lost_everyone_them', { name }),
  };
}

// ---------------------------------------------------------------- carried elsewhere

const FORMAT = 'finstats-key-permissions';

/** What a key may do, whose data and from where, as a text. Never its secret, and not its days, which would be over by the
 *  time they arrive. */
export function exported({ name, permissions, people, ip_allow, ip_deny }: KeyDefinition): string {
  return JSON.stringify(
    { format: FORMAT, version: 1, name, permissions, people, ip_allow: ip_allow ?? [], ip_deny: ip_deny ?? [] },
    null,
    2,
  );
}

const texts = (value: unknown): string[] =>
  Array.isArray(value) ? value.filter((one) => typeof one === 'string' && one.length <= 80).slice(0, 100) : [];

/** What a text holds, if it is such an export, or a bare list of permissions; else null. Nothing in it is trusted further
 *  than its shape: the form offers only what its reader may give, and the server checks the key. */
export function readExport(text: string): KeyDefinition | null {
  let found;
  try {
    found = JSON.parse(text);
  } catch {
    return null;
  }
  const given = Array.isArray(found) ? { permissions: found } : found;
  const permissions = texts(given?.permissions);
  if (!permissions.length) return null;
  return {
    name: typeof given.name === 'string' ? given.name.slice(0, 60) : '',
    permissions,
    people: given.people === 'everyone' ? 'everyone' : 'me',
    ip_allow: texts(given.ip_allow).slice(0, 20),
    ip_deny: texts(given.ip_deny).slice(0, 20),
  };
}
