// Settings → API and MCP: use FinStats from outside. The list of keys, what each opens and how it is doing; the MCP server,
// which takes the same keys; and, under `/settings/keys/new` and `/settings/keys/:id`, the steps that make a key or change
// one (key-form.js). A key is shown once, when it is made or rolled, above the list. Administrators see everybody's.

import { h, icon, num, mount, relEl, dateTime, untilText } from '../dom.js';
import { api, isAbort } from '../api.js';
import { isAdmin } from '../state.js';
import { card, sk, errorState, copyButton, avatar, emptyState } from '../components.js';
import { navigate } from '../router.js';
import { plainTable } from '../tables.js';
import { button } from '../../finui/components/button/button.js';
import { dropdownMenu } from '../../finui/components/dropdown-menu/dropdown-menu.js';
import { codeLine, codeBlock } from '../../finui/components/code-block/code-block.js';
import { status } from '../../finui/components/badge/badge.js';
import { state } from '../state.js';
import { t, tParts } from '../i18n.js';
import { readCatalogue, opensShort, whose, fromWhere, troubles, isCalendarAlone, base, feedUrl, mcpUrl } from './key-words.js';
import { keyStep, forgetDraft, ask, exportDialog, saveTemplateDialog } from './key-form.js';

const NEW = '/settings/keys/new';
// A key just made or rolled, with its secret: handed from the step that made it to the list, which shows it once, to the
// person it was made for. Somebody who signs in after them on the same tab is shown nothing of it.
let fresh = null;
// What was just done to a key, said once above the list, to the one who did it.
let done = null;
const byMe = (x) => ({ by: state.user.id, ...x });
const forMe = (x) => (x && x.by === state.user.id ? x : null);

// ---------------------------------------------------------------- what an assistant or a script is told
const claudeLine = (key) => `claude mcp add --transport http finstats ${mcpUrl()} --header "Authorization: Bearer ${key}"`;
const mcpConfig = (key) => JSON.stringify({ mcpServers: { finstats: { type: 'http', url: mcpUrl(), headers: { Authorization: `Bearer ${key}` } } } }, null, 2);
const curlLine = (key) => `curl -H "Authorization: Bearer ${key}" ${base()}/api/keys/verify`;

const told = (label, help, ...what) => h('div', { class: 'key-told' }, h('h3', { class: 'key-told__title' }, label), help ? h('p', { class: 'fui-field__help' }, help) : null, what);
const mcpLines = (key) => [
  told(t('settings.mcp.claude'), null, codeLine(claudeLine(key), { label: t('settings.mcp.copy_claude') })),
  told(t('settings.mcp.others'), null, codeBlock({ label: t('settings.mcp.others'), panes: [{ key: 'json', label: 'JSON', text: mcpConfig(key), wrap: true }] })),
];

/** The key itself, this once, and what to do with it. */
function freshCard({ k, rolled }, onDone) {
  const calendar = isCalendarAlone(k.permissions);
  const el = card({ id: 'key-fresh', cls: 'key-fresh', title: t(rolled ? 'settings.keys.fresh.rolled' : 'settings.keys.fresh.made', { name: k.name }), sub: t('settings.keys.fresh.once'),
    actions: button({ size: 'sm', onClick: onDone }, icon('check', 13), t('settings.keys.fresh.done')),
    body: h('div', { class: 'key-fresh__body' },
      h('div', { class: 'key-line' }, h('code', { class: 'mono key-token' }, k.key), copyButton(k.key, t('settings.keys.copy_key'))),
      calendar ? told(t('settings.keys.fresh.subscribe'), t('settings.keys.fresh.subscribe_help'), h('div', { class: 'key-line' }, h('code', { class: 'mono key-token' }, feedUrl(k.key)), copyButton(feedUrl(k.key), t('settings.keys.copy_address'))),
        // Only an administrator can set the address (it is one of the access settings), so only they are told to.
        !(state.user && state.user.public_url) && isAdmin() ? h('p', { class: 'fui-field__help' }, t('settings.keys.no_public_url')) : null) : null,
      told(t('settings.keys.fresh.try'), k.starts_at && k.starts_at > Date.now() / 1000 ? t('settings.keys.fresh.try_later', { when: dateTime(k.starts_at) }) : t('settings.keys.fresh.try_help'), codeLine(curlLine(k.key))),
      calendar ? null : mcpLines(k.key)) });
  el.querySelector('.fui-card__title').tabIndex = -1;
  return el;
}

// ---------------------------------------------------------------- the list
// A table, as Cloudflare lists its tokens: the name, what it opens, whose data and from where, and how it is doing, with
// what stands in its way said in full under its state. Sortable, as every table here is.
const COLUMNS = ['settings.keys.name', 'settings.keys.col.permissions', 'settings.keys.about.whose', 'settings.keys.col.status'];
const cell = (column, cls, ...said) => h('td', { class: cls, dataset: { label: t(COLUMNS[column]) } }, said);

function row(cat, k, { roll, revoke, keep }) {
  const wrong = troubles(cat, k), from = fromWhere(k), ended = wrong.some((x) => x.key === 'expired');
  const facts = [
    isAdmin() ? h('span', { class: 'key-item__who' }, avatar(k.user_id, k.user_name, { size: 18, hasImage: k.has_image }), k.mine ? t('settings.keys.by_you') : k.user_name) : null,
    h('span', null, ...tParts('settings.keys.made_when', { when: relEl(k.created_at, '') })),
    k.last_used_at ? h('span', null, ...tParts(k.last_used_ip ? 'settings.keys.used_from' : 'settings.keys.used_when', { when: relEl(k.last_used_at, ''), ip: h('span', { class: 'mono' }, k.last_used_ip || '') })) : h('span', null, t('settings.keys.never_used')),
  ];
  const menu = dropdownMenu({ label: t('settings.keys.actions_for', { name: k.name }), icon: 'moreHorizontal', iconOnly: true, items: () => [
    k.mine ? { label: t('settings.keys.edit'), icon: 'pencil', href: `/settings/keys/${k.id}` } : { label: t('settings.keys.look'), icon: 'eye', href: `/settings/keys/${k.id}` },
    k.mine ? { label: t('settings.keys.roll_ask'), icon: 'refresh', onSelect: () => roll(k) } : null,
    { label: t('settings.keys.export.menu'), icon: 'download', onSelect: () => exportDialog(k) },
    { label: t('settings.keys.template.save_menu'), icon: 'bookmark', onSelect: () => keep(k) },
    { separator: true }, { label: t('settings.keys.revoke_ask'), icon: 'trash', danger: true, onSelect: () => revoke(k) }].filter(Boolean) });
  return h('tr', { class: ['key-item', ended && 'is-ended'], dataset: { key: String(k.id) } },
    h('th', { scope: 'row', class: 'key-item__name' }, h('a', { href: `/settings/keys/${k.id}` }, k.name), h('span', { class: 'key-item__facts' }, facts)),
    cell(1, 'key-item__opens', opensShort(cat, k.permissions)),
    cell(2, 'key-item__data', h('span', null, whose(k)), from ? h('span', { class: 'key-item__more' }, from) : null),
    cell(3, 'key-item__status', wrong.length ? wrong.map((x) => status({ tone: x.tone }, x.label)) : status({ tone: 'good' }, t('settings.keys.state.active')),
      ended ? null : h('span', { class: 'key-item__more', title: k.expires_at ? dateTime(k.expires_at) : null }, k.expires_at ? t('settings.keys.expires_when', { when: untilText(k.expires_at) }) : t('settings.keys.no_end')),
      wrong.map((x) => h('span', { class: 'key-item__why' }, x.why))),
    h('td', { class: 'key-item__menu' }, menu));
}
const table = (cat, keys, acts) => plainTable(h('table', { class: 'key-table' },
  h('thead', null, h('tr', null, COLUMNS.map((c) => h('th', { scope: 'col' }, t(c))), h('td'))),
  h('tbody', null, keys.map((k) => row(cat, k, acts)))));

/** `again` reads the keys anew and draws this in its place, without a blank in between. */
function listView(slot, cat, data, again) {
  const roll = (k) => ask({ title: t('settings.keys.roll_title', { name: k.name }), text: t('settings.keys.roll_text'), yes: t('settings.keys.roll'), busy: t('settings.keys.rolling'),
    act: async () => { fresh = byMe({ k: await api.post(`/keys/${k.id}/roll`), rolled: true }); await again(); window.scrollTo(0, 0); } });
  const revoke = revoker(again);
  const keep = (k) => saveTemplateDialog(k, async (kept) => { done = byMe({ said: t('settings.keys.template.saved', { name: kept.name }) }); await again(); });
  const keys = data.keys, mine = keys.filter((k) => k.mine && !(k.expires_at && k.expires_at <= Date.now() / 1000)).length;
  const full = mine >= data.max;
  const make = button({ variant: 'primary', size: 'sm', href: NEW }, icon('plus', 13), t('settings.keys.make'));
  const shown = forMe(fresh), note = forMe(done) && done.said;
  fresh = done = null;
  const freshEl = shown ? freshCard(shown, () => { freshEl.remove(); make.focus(); }) : null;
  mount(slot, freshEl,
    card({ title: t('settings.keys.title'), sub: t('settings.keys.card_sub'), id: 'keys', actions: h('span', { id: 'key-new' }, make),
      body: [h('p', { class: ['key-note', !note && 'sr-only'], role: 'status', tabindex: -1 }, note ? [icon('check', 14), note] : null),
        keys.length ? table(cat, keys, { roll, revoke, keep }) : emptyState(t('settings.keys.none_yet'), t('settings.keys.none_why')),
        h('p', { class: 'fui-field__help key-foot' }, t(full ? 'settings.keys.foot_full' : 'settings.keys.foot', { mine: num(mine), max: num(data.max) }))] }),
    mcpCard(cat));
  // What the key was pressed on is gone with the list it stood in: the focus goes to what came of it.
  if (freshEl) freshEl.querySelector('.fui-card__title').focus({ preventScroll: true });
  else if (note) slot.querySelector('.key-note').focus({ preventScroll: true });
}

/** Revoke a key once it has been asked about; `after` draws what is left. */
const revoker = (after) => (k) => ask({ title: t('settings.keys.revoke_title', { name: k.name }), text: k.mine ? t('settings.keys.revoke_text') : t('settings.keys.revoke_text_theirs', { name: k.user_name }), yes: t('settings.keys.revoke'), busy: t('settings.keys.revoking'), danger: true,
  act: async () => { await api.del(`/keys/${k.id}`); done = byMe({ said: t('settings.keys.revoked', { name: k.name }) }); await after(); } });

// ---------------------------------------------------------------- the MCP server
function mcpCard(cat) {
  const tpl = cat.templates.some((x) => x.key === 'assistant') ? '?template=assistant' : '';
  return card({ title: t('settings.mcp.title'), sub: t('settings.mcp.sub'), id: 'mcp', actions: button({ size: 'sm', href: NEW + tpl }, icon('plus', 13), t('settings.mcp.make')),
    body: h('div', { class: 'key-fresh__body' }, h('p', { class: 'key-mcp__what' }, t('settings.mcp.what')),
      told(t('settings.mcp.address'), null, codeLine(mcpUrl(), { label: t('settings.keys.copy_address') })),
      mcpLines('fs_…')) });
}

export default {
  key: 'keys', label: t('settings.sections.keys.label'), sub: t('settings.sections.keys.sub'), group: t('settings.groups.account'), icon: 'key',
  visible: () => true,
  entries: [
    { id: 'keys', label: t('settings.keys.title'), hint: t('settings.keys.keys_hint') },
    { id: 'key-new', label: t('settings.keys.make'), hint: t('settings.keys.make_hint') },
    { id: 'mcp', label: t('settings.mcp.title'), hint: t('settings.mcp.hint') },
  ],
  async render(slot, store) {
    const id = store.ctx.params.task;
    if (!slot.firstChild) mount(slot, card({ title: t('settings.keys.title'), sub: t('settings.keys.card_sub'), body: sk.rows(4) }));
    let data, cat;
    try {
      const opts = { signal: store.signal };
      const [a, b] = await Promise.all([api.get('/keys', null, opts), api.get('/keys/permissions', null, opts)]);
      data = a; cat = readCatalogue(b);
    } catch (e) {
      if (isAbort(e) || e.status === 401) return;
      mount(slot, errorState(e, () => this.render(slot, store))); return;
    }
    if (!id) { forgetDraft(); listView(slot, cat, data, () => this.render(slot, store)); return; }
    const mine = data.keys.filter((k) => k.mine && !(k.expires_at && k.expires_at <= Date.now() / 1000)).length;
    keyStep(slot, { id, query: store.ctx.query, cat, keys: data.keys, full: mine >= data.max ? num(data.max) : null,
      onMade: (k, edited) => { if (edited) done = byMe({ said: t('settings.keys.saved', { name: k.name }) }); else fresh = byMe({ k, rolled: false }); },
      revoke: revoker(() => navigate('/settings/keys', { replace: true })), refresh: () => this.render(slot, store) });
  },
};
