// A key while it is being filled in: what the form holds, how it changes, what may be chosen next, and what is wrong with
// it as far as this page can tell. It is kept in memory, for the person who filled it in, until the key is made or the
// list is opened again, so Back goes a step back with everything as it was left. The server holds every rule and judges
// the key; nothing here is drawing.

import { parseDay } from '@/lib/format';
import { t } from '@/lib/i18n';
import { me } from '@/lib/state';
import { shared, useShared } from '@/lib/store';
import {
  type ApiKey,
  type Catalogue,
  type KeyBody,
  type KeyDefinition,
  type Level,
  listed,
  type People,
} from './key-words';

/** One thing the key may open. Either is chosen first: the area leaves only its permissions, the permission says its area. */
export interface Row {
  key: number;
  area: string;
  group: string | null;
  level: Level;
}
export type Operator = 'allow' | 'deny';
export interface Address {
  key: number;
  op: Operator;
  value: string;
}
/** How long it works: one of the lengths, until revoked, or until a day. */
export type Length = 'd30' | 'd90' | 'year' | 'never' | 'day';
export const LENGTHS = { d30: 30, d90: 90, year: 365 } as const;

/** The fields a refusal may name. */
export interface Refusal {
  field: string;
  message: string;
}

export interface Draft {
  /** Who is filling it in. */
  by: string;
  /** The key being changed, as it is now. */
  was: ApiKey | null;
  template: string | null;
  /** The name of the template of one's own it was filled in from. */
  from: string | null;
  /** What was left out of what it was filled in from. */
  note: string | null;
  name: string;
  rows: Row[];
  people: People;
  addresses: Address[];
  /** Days are 'YYYY-MM-DD'. */
  startDay: string | null;
  endDay: string | null;
  length: Length;
  /** What the server said when the key was sent, to be said at its field. */
  refusal: Refusal | null;
}

// ---------------------------------------------------------------- days

const two = (n: number) => String(n).padStart(2, '0');
const dayOf = (date: Date) => `${date.getFullYear()}-${two(date.getMonth() + 1)}-${two(date.getDate())}`;
const dayOfMoment = (seconds: number | null | undefined) => (seconds ? dayOf(new Date(seconds * 1000)) : null);
function daysFromNow(days: number): string {
  const date = new Date();
  date.setDate(date.getDate() + days);
  return dayOf(date);
}
const startOf = (day: string) => Math.floor(parseDay(day).getTime() / 1000);
/** The last second of a day: a key that works until the 5th works on the 5th. */
function endOf(day: string): number {
  const next = parseDay(day);
  next.setDate(next.getDate() + 1);
  return Math.floor(next.getTime() / 1000) - 1;
}

/** A day typed in `format`, the way this person has chosen to write days, as YYYY-MM-DD; null for anything else, which the
 *  field reads in its own ways. Those take 03/04 for the 3rd of April, as this one must not for whoever writes the month
 *  first. */
export function dayAsWritten(text: string, format: string): string | null {
  const typed = /^(\d{1,4})[./-](\d{1,2})[./-](\d{1,4})$/.exec(text.trim());
  if (!format || !typed) return null;
  const {
    yyyy = '',
    mm = '',
    dd = '',
  } = Object.fromEntries(format.split(/[./-]/).map((part, i) => [part, typed[i + 1]!]));
  return yyyy.length === 4 ? `${yyyy}-${two(Number(mm))}-${two(Number(dd))}` : null;
}

// ---------------------------------------------------------------- beginning one

let rowsMade = 0;
const row = (group: string | null = null, level: Level = 'read'): Row => ({ key: ++rowsMade, area: '', group, level });
const rowOf = (permission: string) => {
  const [group, level] = permission.split(':');
  return row(group, level as Level);
};
const rowsOf = (permissions: string[]) => (permissions.length ? permissions.map(rowOf) : [row()]);
const addressesOf = ({ ip_allow, ip_deny }: Pick<KeyDefinition, 'ip_allow' | 'ip_deny'>): Address[] => [
  ...(ip_allow ?? []).map((value) => ({ key: ++rowsMade, op: 'allow' as const, value })),
  ...(ip_deny ?? []).map((value) => ({ key: ++rowsMade, op: 'deny' as const, value })),
];

const blank = (): Draft => ({
  by: me().id,
  was: null,
  template: null,
  from: null,
  note: null,
  name: '',
  rows: [row()],
  people: 'me',
  addresses: [],
  startDay: null,
  endDay: null,
  length: 'never',
  refusal: null,
});

/** From one of FinStats' templates, one of one's own, an import, or nothing. Of the middle two only what may be given now
 *  is filled in, and what was left out is said. */
function startDraft(catalogue: Catalogue, template: string): Draft {
  const begun = { ...blank(), template };
  const ours = catalogue.templates.find((one) => one.key === template);
  if (ours) return { ...begun, rows: rowsOf(ours.permissions), people: ours.people };

  const own = catalogue.saved.find((one) => `saved-${one.id}` === template);
  const given = own ?? (template === 'import' ? imported : null);
  if (!given) return begun;
  const { permissions, people, left } = catalogue.fit(given);
  return {
    ...begun,
    rows: rowsOf(catalogue.sort(permissions)),
    people,
    note: left.length ? t('settings.keys.import.left_out', { list: listed(left) }) : null,
    ...(own ? { from: own.name } : { name: imported!.name, addresses: addressesOf(imported!) }),
  };
}

function draftOf(catalogue: Catalogue, key: ApiKey): Draft {
  return {
    ...blank(),
    was: key,
    name: key.name,
    rows: rowsOf(catalogue.sort(key.permissions)),
    people: key.people === 'everyone' && catalogue.mayEveryone ? 'everyone' : 'me',
    addresses: addressesOf(key),
    startDay: dayOfMoment(key.starts_at),
    endDay: dayOfMoment(key.expires_at),
    length: key.expires_at ? 'day' : 'never',
  };
}

// ---------------------------------------------------------------- the one being filled in

const held = shared<Draft | null>(null);
/** What was imported, from the dialog that read it to the form it fills in. */
let imported: KeyDefinition | null = null;

export const useDraft = () => useShared(held)!;
export const change = (patch: Partial<Draft>) => held.set({ ...held.get()!, ...patch });
export function forgetDraft(): void {
  held.set(null);
  imported = null;
}
export function bringIn(definition: KeyDefinition): void {
  held.set(null);
  imported = definition;
}

/** The draft there is, if it is this person's and of this key (null: of a new one). */
function draftFor(id: number | null): Draft | null {
  const draft = held.get();
  return draft && draft.by === me().id && (draft.was?.id ?? null) === id ? draft : null;
}
/** Is a new key being filled in? */
export const isFillingIn = () => !!draftFor(null);
/** May the form open on an import: one was read, or is being filled in from. */
export const hasImport = () => !!imported || draftFor(null)?.template === 'import';

/** The draft of a new key from `template`: the one under way, or another, which takes along what the first had of its own. */
export function openDraft(catalogue: Catalogue, template: string): void {
  const under = draftFor(null);
  if (under?.template !== template) held.set(startDraft(catalogue, template));
}
/** Another template for the key being filled in, which keeps the name and the addresses it was given. */
export function chooseTemplate(catalogue: Catalogue, template: string): void {
  const under = draftFor(null);
  if (under?.template === template) return;
  held.set({ ...startDraft(catalogue, template), ...(under && { name: under.name, addresses: under.addresses }) });
}
/** The draft that changes `key`. Answers whether it was under way already. */
export function openChange(catalogue: Catalogue, key: ApiKey): boolean {
  if (draftFor(key.id)) return true;
  held.set(draftOf(catalogue, key));
  return false;
}

// ---------------------------------------------------------------- the rows

export const permissionOf = ({ group, level }: Row) => `${group}:${level}`;

/** The area a row is in: its permission's, or the one chosen before any permission is. */
export const areaOf = (catalogue: Catalogue, { group, area }: Row) =>
  group ? (catalogue.group(group)?.area ?? '') : area;
export const nameOf = (catalogue: Catalogue, { group }: Row) => catalogue.group(group)?.label ?? group ?? '';

/** May this person give what the row says? A key they made may hold what they have lost since. */
export const isHeld = (catalogue: Catalogue, { group, level }: Row) =>
  !group || catalogue.givable(catalogue.group(group)).some((one) => one.level === level);
/** It is about the whole server, and the key is for one's own data. */
export const needsEveryone = (catalogue: Catalogue, one: Row, people: People) =>
  !!one.group && people !== 'everyone' && isHeld(catalogue, one) && !!catalogue.levelOf(permissionOf(one))?.everyone;

/** The groups a row may still choose: what no other row has and this person may give, and its own. */
export function offered(catalogue: Catalogue, rows: Row[], to?: Row) {
  const taken = new Set(rows.filter((one) => one !== to).map((one) => one.group));
  return catalogue.groups.filter(
    (group) => !taken.has(group.key) && (catalogue.givable(group).length > 0 || group.key === to?.group),
  );
}

export const withArea = (catalogue: Catalogue, one: Row, area: string): Row => ({
  ...one,
  area,
  group: one.group && catalogue.group(one.group)?.area === area ? one.group : null,
});

/** Another permission; how far it goes stays, if this one may go as far. */
export function withGroup(catalogue: Catalogue, one: Row, key: string): Row {
  const group = catalogue.group(key);
  if (!group) return { ...one, group: null };
  const levels = catalogue.givable(group).map(({ level }) => level);
  return { ...one, group: key, area: group.area, level: levels.includes(one.level) ? one.level : levels[0]! };
}

const replaced = <T extends { key: number }>(all: T[], next: T) =>
  all.map((one) => (one.key === next.key ? next : one));
const without = <T extends { key: number }>(all: T[], gone: T) => all.filter((one) => one.key !== gone.key);

export const addRow = ({ rows }: Draft) => change({ rows: [...rows, row()] });
export const setRow = ({ rows }: Draft, next: Row) => change({ rows: replaced(rows, next) });
/** The last row leaves an empty one in its place. */
export const removeRow = ({ rows }: Draft, gone: Row) =>
  change({ rows: rows.length > 1 ? without(rows, gone) : [row()] });

export const addAddress = ({ addresses }: Draft) =>
  change({ addresses: [...addresses, { key: ++rowsMade, op: 'allow', value: '' }] });
export const setAddress = ({ addresses }: Draft, next: Address) => change({ addresses: replaced(addresses, next) });
export const removeAddress = ({ addresses }: Draft, gone: Address) => change({ addresses: without(addresses, gone) });

export const setLength = (length: Length) =>
  change({ length, ...(length !== 'day' && { endDay: length === 'never' ? null : daysFromNow(LENGTHS[length]) }) });
export const setEndDay = (endDay: string | null) => change({ endDay, length: endDay ? 'day' : 'never' });

// ---------------------------------------------------------------- what it comes to

/** What the server is sent. A day nobody changed keeps the very second it was. */
export function bodyOf({ name, rows, people, addresses, startDay, endDay, was }: Draft): KeyBody {
  const valuesOf = (op: Operator) =>
    addresses
      .filter((one) => one.op === op)
      .map(({ value }) => value.trim())
      .filter(Boolean);
  const moment = (day: string | null, before: number | null | undefined, of: (day: string) => number) => {
    if (!day) return null;
    return before && dayOfMoment(before) === day ? before : of(day);
  };
  return {
    name: name.trim(),
    permissions: rows.filter((one) => one.group).map(permissionOf),
    people,
    ip_allow: valuesOf('allow'),
    ip_deny: valuesOf('deny'),
    starts_at: moment(startDay, was?.starts_at, startOf),
    expires_at: moment(endDay, was?.expires_at, endOf),
  };
}

/** What is wrong with a draft, by where it is said; rows and addresses by their key. */
export interface Faults {
  name?: string;
  rows?: string;
  row?: Record<number, string>;
  people?: string;
  address?: Record<number, string>;
  starts?: string;
  ends?: string;
  form?: string;
}
export interface Checked {
  faults: Faults;
  /** The id of the first field to mend; null when the key can go on. */
  focus: string | null;
}

export const ids = {
  name: 'key-name',
  row: (i: number) => `key-row-${i}`,
  removeRow: (i: number) => `key-row-${i}-remove`,
  everyone: (i: number) => `key-row-${i}-everyone`,
  people: 'key-whose',
  address: (i: number) => `key-address-${i}`,
  starts: 'key-starts',
  ends: 'key-ends',
};

/** What is already known to be wrong, said where it is. */
export function check(catalogue: Catalogue, draft: Draft): Checked {
  const faults: Faults = {},
    focus: string[] = [];
  const { rows, people, startDay, endDay, length } = draft;

  if (!draft.name.trim()) {
    faults.name = t('settings.keys.name_missing');
    focus.push(ids.name);
  }
  if (rows.every((one) => !one.group)) {
    faults.rows = t('settings.keys.row.none');
    focus.push(ids.row(0));
  } else {
    rows.forEach((one, i) => {
      if (!one.group) {
        faults.row = { ...faults.row, [one.key]: t('settings.keys.row.empty') };
        focus.push(ids.row(i));
      } else if (!isHeld(catalogue, one))
        focus.push(ids.removeRow(i)); // what is wrong stands under the row already
      else if (needsEveryone(catalogue, one, people)) focus.push(ids.everyone(i));
    });
  }
  const ends = endFault(startDay, endDay, length);
  if (ends) {
    faults.ends = ends;
    focus.push(ids.ends);
  }
  return { faults, focus: focus[0] ?? null };
}

function endFault(startDay: string | null, endDay: string | null, length: Length): string | undefined {
  if (length === 'day' && !endDay) return t('settings.keys.ends_missing');
  if (!endDay) return undefined;
  if (endDay < daysFromNow(0)) return t('settings.keys.ends_past');
  return startDay && endDay < startDay ? t('settings.keys.ends_before') : undefined;
}

/** What the server said when the key was sent, at the field it is about, and at the very address when it names one. */
export function placeRefusal({ addresses }: Draft, { field, message }: Refusal): Checked {
  const operator = ({ ip_allow: 'allow', ip_deny: 'deny' } as Record<string, Operator>)[field];
  if (operator) {
    const sent = addresses.filter((one) => one.op === operator && one.value.trim());
    const about = sent.find((one) => message.includes(one.value.trim())) ?? sent[0];
    if (about) return { faults: { address: { [about.key]: message } }, focus: ids.address(addresses.indexOf(about)) };
  }
  const places: Record<string, Checked> = {
    name: { faults: { name: message }, focus: ids.name },
    permissions: { faults: { rows: message }, focus: ids.row(0) },
    people: { faults: { people: message }, focus: ids.people },
    starts_at: { faults: { starts: message }, focus: ids.starts },
    expires_at: { faults: { ends: message }, focus: ids.ends },
  };
  return places[field] ?? { faults: { form: message }, focus: null };
}
