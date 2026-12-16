// An API key in words: what the list, the form and its summary all say about one. The names and the
// sentences of the permissions are the server's (`GET /keys/permissions`), already in the reader's language.

import { h, dateTime, dateOnly, untilText } from '../dom.js';
import { state } from '../state.js';
import { t } from '../i18n.js';

/** FinStats' address as a calendar or an assistant should have it: the one it is told it has, else the one in use here. */
export const base = () => ((state.user && state.user.public_url) || location.origin).replace(/\/+$/, '');
export const feedUrl = (key) => `${base()}/api/calendar.ics?key=${encodeURIComponent(key)}`;
export const mcpUrl = () => `${base()}/mcp`;

// The server's own words for the two levels, as its refusals say them (`Activity: Read`).
const levelWord = (l) => t(l === 'edit' ? 'server.grants.level.edit' : 'server.grants.level.read');

/** The catalogue by name: `group(key)`, `level(permission)`, `said(permission)` ("Activity: Read"), `sort(permissions)`. */
export function readCatalogue(c) {
  const groups = new Map(c.groups.map((g) => [g.key, g]));
  const order = [...groups.keys()];
  const split = (p) => String(p).split(':');
  const group = (p) => groups.get(split(p)[0]) || null;
  const level = (p) => (group(p) ? group(p).levels.find((l) => l.permission === p) : null) || null;
  return {
    areas: c.areas, groups: c.groups, templates: c.templates, saved: c.saved || [], savedMax: c.saved_max || 0, mayEveryone: c.may_everyone, group, level,
    levelWord,
    /** What of a template of one's own, or of an import, this person may give a key now: each group once at its highest
     *  level, whose data as far as they may, and `left`: what was left out, in words. */
    fit(def) {
      const levels = new Map(), left = [];
      for (const p of def.permissions) {
        const l = level(p);
        if (!l || !l.grantable) { left.push(group(p) ? `${group(p).label}: ${levelWord(split(p)[1])}` : p); continue; }
        if (levels.get(split(p)[0]) !== 'edit') levels.set(split(p)[0], l.level);
      }
      return { permissions: [...levels].map(([g, lv]) => `${g}:${lv}`), people: def.people === 'everyone' && c.may_everyone ? 'everyone' : 'me', left };
    },
    // A permission this page has no words for (a key made by a newer FinStats) is shown as the API writes it.
    said: (p) => (group(p) ? `${group(p).label}: ${levelWord(split(p)[1])}` : p),
    sort: (list) => [...list].sort((a, b) => order.indexOf(split(a)[0]) - order.indexOf(split(b)[0])),
    /** What a permission opens, a sentence for each level it holds: Edit is Read and what it adds. */
    whats: (p) => { const g = group(p), at = g ? g.levels.findIndex((l) => l.permission === p) : -1; return g ? g.levels.slice(0, at + 1).map((l) => l.what) : []; },
    /** The levels of a group this person may give a key. */
    givable: (g) => g.levels.filter((l) => l.grantable),
  };
}

export const isCalendarAlone = (permissions) => permissions.length === 1 && permissions[0] === 'calendar:read';

// A browser without a language's lists joins them in English (Chromium and Nynorsk: "Lese, and Server"), so the last word
// of a list is the catalogue's.
export const listed = (items) => (items.length < 2 ? items.join('') : t('settings.keys.list', { list: items.slice(0, -1).join(', '), last: items[items.length - 1] }));

/** "Activity: Read, Library: Read and 3 more". */
export function opensShort(cat, permissions, most = 3) {
  const words = cat.sort(permissions).map(cat.said);
  return words.length <= most + 1 ? listed(words) : t('settings.keys.opens_more', { list: words.slice(0, most).join(', '), count: words.length - most });
}

/** Whose data, from the reader's side: their own, everybody's, or (another's key) its maker's. A key made for everybody's
 *  by somebody who may no longer see it reads its maker's alone. */
export function whose(k) {
  if (k.people === 'everyone' && !(k.lost || []).includes('everyone')) return t('settings.keys.whose.everyone');
  return k.mine === false ? t('settings.keys.whose.theirs', { name: k.user_name }) : t('settings.keys.whose.me');
}

/** Where it may be used from, or null for anywhere. */
export function fromWhere(k) {
  const allow = k.ip_allow || [], deny = k.ip_deny || [];
  if (allow.length && deny.length) return t('settings.keys.from.both', { allow: listed(allow), deny: listed(deny) });
  if (allow.length) return t('settings.keys.from.allow', { list: listed(allow) });
  return deny.length ? t('settings.keys.from.deny', { list: listed(deny) }) : null;
}

/** When it works, as a sentence. */
export function whenWorks(k) {
  const from = k.starts_at && dateOnly(k.starts_at), to = k.expires_at && dateOnly(k.expires_at);
  if (from && to) return t('settings.keys.when.between', { from, to });
  if (from) return t('settings.keys.when.from', { from });
  return to ? t('settings.keys.when.until', { to }) : t('settings.keys.when.always');
}

/** What stands in its way now: `{ tone, label, why }`, worst first; empty for a key that does all it says. */
export function troubles(cat, k, now = Date.now() / 1000) {
  const out = [];
  if (k.expires_at && k.expires_at <= now) out.push({ key: 'expired', tone: 'critical', label: t('settings.keys.state.expired'), why: t('settings.keys.state.expired_why', { when: dateTime(k.expires_at) }) });
  else if (k.starts_at && k.starts_at > now) out.push({ key: 'waiting', tone: 'info', label: t('settings.keys.state.waiting'), why: t('settings.keys.state.waiting_why', { when: dateTime(k.starts_at), until: untilText(k.starts_at) }) });
  const lost = (k.lost || []).filter((p) => p !== 'everyone');
  if (lost.length) {
    const list = listed(cat.sort(lost).map(cat.said));
    const all = lost.length >= k.permissions.length;
    out.push({ key: 'lost', tone: 'warning', label: t(all ? 'settings.keys.state.lost_all' : 'settings.keys.state.lost'),
      why: k.mine ? t('settings.keys.state.lost_why_me', { list }) : t('settings.keys.state.lost_why_them', { list, name: k.user_name }) });
  }
  if ((k.lost || []).includes('everyone')) out.push({ key: 'lost-everyone', tone: 'warning', label: t('settings.keys.state.lost_everyone'),
    why: k.mine ? t('settings.keys.state.lost_everyone_me') : t('settings.keys.state.lost_everyone_them', { name: k.user_name }) });
  return out;
}

// ---------------------------------------------------------------- carried elsewhere
// What of a key can be exported and imported: what it may do, whose data and from where. Never its secret, and not its
// days, which would be over by the time they arrive.
const FORMAT = 'finstats-key-permissions';
export const exported = (k) => JSON.stringify({ format: FORMAT, version: 1, name: k.name, permissions: k.permissions, people: k.people, ip_allow: k.ip_allow || [], ip_deny: k.ip_deny || [] }, null, 2);
/** What a text holds, if it is such an export, or a bare list of permissions; else null. Nothing in it is trusted further
 *  than its shape: the form offers only what its reader may give, and the server checks the key. */
export function readExport(text) {
  let v;
  try { v = JSON.parse(text); } catch { return null; }
  if (Array.isArray(v)) v = { permissions: v };
  if (!v || typeof v !== 'object' || !Array.isArray(v.permissions)) return null;
  const texts = (x) => (Array.isArray(x) ? x.filter((s) => typeof s === 'string' && s.length <= 80).slice(0, 100) : []);
  const permissions = texts(v.permissions);
  if (!permissions.length) return null;
  return { name: typeof v.name === 'string' ? v.name.slice(0, 60) : '', permissions, people: v.people === 'everyone' ? 'everyone' : 'me', ip_allow: texts(v.ip_allow).slice(0, 20), ip_deny: texts(v.ip_deny).slice(0, 20) };
}

/** One of a key's lines: what it is about, and what it says. */
export const line = (label, ...said) => h('div', { class: 'key-line-item' }, h('dt', null, label), h('dd', null, said));
