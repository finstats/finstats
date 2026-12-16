// Settings → API and MCP, making a key and changing one, in the shape of Cloudflare's API tokens: a template or nothing,
// the form (rows of area, permission and access; whose data; addresses by operator; the days it works), and what it comes to
// in plain words before it is made. Each step has an address (`/settings/keys/new`, `…/new?template=dashboard`, `…?step=summary`,
// and `/settings/keys/:id` for a key there is), so Back goes a step back with everything as it was left. What has been
// filled in is kept here, in memory, until the key is made or its list is opened again. The server holds every rule:
// what this page can tell beforehand it says beside the field, and what the server refuses is said there too.

import { h, icon, mount, calendarDate, dateFormatChoice, parseDay as localDay } from '../dom.js';
import { api } from '../api.js';
import { state } from '../state.js';
import { navigate } from '../router.js';
import { card, setBusy, inlineError, formField, emptyState, openModal } from '../components.js';
import { textArea } from '../../finui/components/field/field.js';
import { codeBlock } from '../../finui/components/code-block/code-block.js';
import { button } from '../../finui/components/button/button.js';
import { chipChoice } from '../../finui/components/chip/chip.js';
import { callout } from '../../finui/components/callout/callout.js';
import { datePicker } from '../../finui/components/date-picker/date-picker.js';
import { badge } from '../../finui/components/badge/badge.js';
import { t } from '../i18n.js';
import { line, listed, opensShort, whose, fromWhere, whenWorks, troubles, isCalendarAlone, exported, readExport } from './key-words.js';

const LIST = '/settings/keys';
let draft = null;
// What was imported, from the dialog that read it to the form it fills in.
let incoming = null;
export const forgetDraft = () => { draft = null; incoming = null; };

// ---------------------------------------------------------------- days
const two = (n) => String(n).padStart(2, '0');
const dayOf = (d) => `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}`;
const dayOfTs = (ts) => (ts ? dayOf(new Date(ts * 1000)) : null);
const dayAhead = (n) => { const d = new Date(); d.setDate(d.getDate() + n); return dayOf(d); };
const startOf = (day) => Math.floor(localDay(day).getTime() / 1000);
/** The last second of a day: a key that works until the 5th works on the 5th. */
const endOf = (day) => { const d = localDay(day); d.setDate(d.getDate() + 1); return Math.floor(d.getTime() / 1000) - 1; };
const LENGTHS = [[30, 'd30'], [90, 'd90'], [365, 'year']];

/** A day typed the way this person has chosen to write days, as YYYY-MM-DD; anything else is left to the field, which
 *  reads the common ways and takes 03/04 for the 3rd of April, as this one must not for whoever writes the month first. */
function asTyped(text) {
  const format = dateFormatChoice(), m = /^(\d{1,4})[./-](\d{1,2})[./-](\d{1,4})$/.exec(text.trim());
  if (!format || !m) return text;
  const parts = Object.fromEntries(format.split(/[./-]/).map((p, i) => [p, m[i + 1]]));
  return parts.yyyy.length === 4 ? `${parts.yyyy}-${two(parts.mm)}-${two(parts.dd)}` : text;
}
/** FinUI's date picker, reading and writing days in the format chosen in Appearance. */
function dayField({ id, label, value, onChange }) {
  const el = datePicker({ id, label, value, onChange: (day) => { show(day); onChange(day); } });
  const input = el.querySelector('input');
  const show = (day) => { if (day && dateFormatChoice()) input.value = calendarDate(localDay(day)); };
  el.addEventListener('change', () => { input.value = asTyped(input.value); }, true);
  show(value);
  return { el, input };
}

// ---------------------------------------------------------------- what is being made
const emptyRow = () => ({ area: '', group: null, level: 'read' });
const fromTemplate = (tpl) => ({ rows: tpl ? tpl.permissions.map(rowOf) : [emptyRow()], people: tpl ? tpl.people : 'me' });
const rowOf = (p) => { const [group, level] = p.split(':'); return { group, level }; };
const permissionOf = (r) => `${r.group}:${r.level}`;

const savedOf = (cat, template) => { const m = /^saved-(\d+)$/.exec(template || ''); return m ? cat.saved.find((x) => String(x.id) === m[1]) || null : null; };
function startDraft(cat, template) {
  const blank = { by: state.user.id, id: null, template, name: '', addresses: [], startDay: null, endDay: null, length: 'never' };
  const tpl = cat.templates.find((x) => x.key === template) || null;
  // One of one's own, or an import: only what may be given now is filled in, and what was left out is said.
  const own = savedOf(cat, template), def = own || (template === 'import' ? incoming : null);
  if (tpl || !def) return { ...blank, ...fromTemplate(tpl) };
  const fit = cat.fit(def), carried = !own;
  return { ...blank, name: carried ? def.name : '', rows: fit.permissions.length ? cat.sort(fit.permissions).map(rowOf) : [emptyRow()], people: fit.people, from: own ? own.name : null,
    addresses: carried ? [...def.ip_allow.map((value) => ({ op: 'allow', value })), ...def.ip_deny.map((value) => ({ op: 'deny', value }))] : [],
    note: fit.left.length ? t('settings.keys.import.left_out', { list: listed(fit.left) }) : null };
}
function draftOf(cat, k) {
  const addresses = [...(k.ip_allow || []).map((value) => ({ op: 'allow', value })), ...(k.ip_deny || []).map((value) => ({ op: 'deny', value }))];
  return { by: state.user.id, id: k.id, was: k, name: k.name, rows: cat.sort(k.permissions).map(rowOf), people: k.people === 'everyone' && cat.mayEveryone ? 'everyone' : 'me',
    addresses, startDay: dayOfTs(k.starts_at), endDay: dayOfTs(k.expires_at), length: k.expires_at ? 'day' : 'never' };
}
/** What the server is sent. A day nobody changed keeps the very second it was. */
function bodyOf(d) {
  const of = (op) => d.addresses.filter((a) => a.op === op).map((a) => a.value.trim()).filter(Boolean);
  const same = (day, ts) => d.was && day && dayOfTs(ts) === day;
  return { name: d.name.trim(), permissions: d.rows.filter((r) => r.group).map(permissionOf), people: d.people, ip_allow: of('allow'), ip_deny: of('deny'),
    starts_at: !d.startDay ? null : same(d.startDay, d.was?.starts_at) ? d.was.starts_at : startOf(d.startDay),
    expires_at: !d.endDay ? null : same(d.endDay, d.was?.expires_at) ? d.was.expires_at : endOf(d.endDay) };
}

// ---------------------------------------------------------------- the way through
const formUrl = (d) => (d.id ? `${LIST}/${d.id}` : `${LIST}/new?template=${encodeURIComponent(d.template)}`);
const summaryUrl = (d) => (d.id ? `${LIST}/${d.id}?step=summary` : `${LIST}/new?step=summary`);

/** A step drawn: the way back to the list, and the step itself, whose heading gets the focus. */
function stage(slot, { title = null, sub = null, body }) {
  const main = card({ title, sub, body, cls: 'key-stage' });
  const heading = main.querySelector('.fui-card__title');
  if (heading) heading.tabIndex = -1;
  mount(slot, h('a', { class: 'back-link', href: LIST }, icon('chevronLeft', 14), t('settings.keys.all')), main);
  if (heading) heading.focus({ preventScroll: true });
}
/** A column's name over the rows of selects under it. The selects carry their own names, so these are for the eye. */
const columns = (cls, ...names) => h('div', { class: ['key-cols', cls], 'aria-hidden': 'true' }, names.map((n) => h('span', null, n)));
const select = (props, ...options) => h('select', { class: 'fui-field__input', ...props }, options);

// ---------------------------------------------------------------- dialogs: a question, an export, a template, an import
/** A question before something that cannot be taken back; `act` is awaited, and what it fails with is said here. */
export function ask({ title, text, yes, busy, danger = false, act }) {
  const go = button({ variant: danger ? 'danger' : 'primary' }, yes), no = button({ variant: 'ghost' }, t('common.cancel')), err = h('div');
  const modal = openModal({ title, initialFocus: no, body: h('div', { class: 'stack' }, h('p', null, text), err, h('div', { class: 'form-actions key-ask' }, no, go)) });
  no.addEventListener('click', () => modal.close());
  go.addEventListener('click', async () => {
    mount(err); setBusy(go, true, busy);
    try { await act(); modal.close(); } catch (e) { setBusy(go, false); mount(err, inlineError('key-ask-err', e.message)); }
  });
}

/** What a key may do, as a text to keep or to carry to another FinStats. `k`: a key, or what a form comes to. */
export function exportDialog(k) {
  const text = exported(k);
  const save = button({ size: 'sm', onClick: () => {
    // The file is made here, of this text alone; the name is letters and digits of the key's own.
    const url = URL.createObjectURL(new Blob([text], { type: 'application/json' })), a = document.createElement('a');
    a.href = url; a.download = `${(k.name || 'key').toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '') || 'key'}.finstats-key.json`;
    a.click(); setTimeout(() => URL.revokeObjectURL(url), 1000);
  } }, icon('download', 13), t('settings.keys.export.download'));
  const done = button({ variant: 'ghost' }, t('common.close'));
  const modal = openModal({ title: t('settings.keys.export.title', { name: k.name }), initialFocus: done,
    body: h('div', { class: 'stack key-export' }, h('p', { class: 'fui-field__help' }, t('settings.keys.export.help')),
      codeBlock({ label: t('settings.keys.export.title', { name: k.name }), panes: [{ key: 'json', label: 'JSON', text, wrap: true }] }),
      h('div', { class: 'form-actions key-ask' }, save, done)) });
  done.addEventListener('click', () => modal.close());
}

/** Keep what a key may do as a template of one's own. `after(saved)` once the server has it. */
export function saveTemplateDialog(k, after) {
  const name = formField({ id: 'key-template-name', label: t('settings.keys.template.name'), autocomplete: 'off', help: t('settings.keys.template.help') });
  name.input.value = k.name || '';
  const save = button({ variant: 'primary', type: 'submit' }, t('settings.keys.template.save')), no = button({ variant: 'ghost' }, t('common.cancel')), err = h('div');
  const form = h('form', { class: 'stack', noValidate: true }, name.el, err, h('div', { class: 'form-actions key-ask' }, no, save));
  const modal = openModal({ title: t('settings.keys.template.title'), initialFocus: name.input, body: form });
  no.addEventListener('click', () => modal.close());
  form.addEventListener('submit', async (e) => {
    e.preventDefault();
    mount(err); name.setError(''); setBusy(save, true, t('settings.common.saving'));
    try {
      const saved = await api.post('/keys/templates', { name: name.input.value.trim(), permissions: k.permissions, people: k.people });
      modal.close(); after(saved);
    } catch (x) {
      setBusy(save, false);
      if (x.field === 'name') { name.setError(x.message); name.input.focus(); } else mount(err, inlineError('key-template-err', x.message));
    }
  });
}

/** Read an export, typed in or from a file, and go on to the form it fills in. Nothing is made here. */
function importDialog() {
  const text = textArea({ id: 'key-import-text', label: t('settings.keys.import.text'), help: t('settings.keys.import.help'), rows: 9, placeholder: '{ "permissions": ["activity:read"], "people": "me" }' });
  text.input.classList.add('mono'); text.input.spellcheck = false;
  const err = h('div');
  const file = h('input', { type: 'file', id: 'key-import-file', accept: '.json,application/json', class: 'sr-only', onChange: async () => {
    const f = file.files && file.files[0];
    // An export is a few lines; anything large is something else.
    if (f) { text.input.value = f.size > 100_000 ? '' : await f.text(); mount(err, f.size > 100_000 ? inlineError('key-import-err', t('settings.keys.import.bad')) : null); text.input.focus(); }
  } });
  const go = button({ variant: 'primary', type: 'submit' }, t('settings.keys.import.go')), no = button({ variant: 'ghost' }, t('common.cancel'));
  const form = h('form', { class: 'stack', noValidate: true }, text.el, h('div', null, button({ size: 'sm', tag: 'label', htmlFor: 'key-import-file' }, icon('upload', 13), t('settings.keys.import.file')), file), err,
    h('div', { class: 'form-actions key-ask' }, no, go));
  const modal = openModal({ title: t('settings.keys.import.title'), initialFocus: text.input, body: form });
  no.addEventListener('click', () => modal.close());
  form.addEventListener('submit', (e) => {
    e.preventDefault();
    const def = readExport(text.input.value);
    if (!def) { mount(err, inlineError('key-import-err', t('settings.keys.import.bad'))); text.input.focus(); return; }
    incoming = def; draft = null;
    modal.close(); navigate(`${LIST}/new?template=import`);
  });
}

// ---------------------------------------------------------------- 1: what to start from
function chooseStart(slot, cat, full, refresh) {
  const pick = (key) => { if (!draft || draft.template !== key) draft = { ...startDraft(cat, key), ...(draft && !draft.id && { name: draft.name, addresses: draft.addresses }) }; };
  const row = ({ key, label, what }, ...controls) => h('li', { class: 'key-template', dataset: { row: key } },
    h('div', { class: 'key-template__text' }, h('span', { class: 'key-template__name', id: `key-template-${key}` }, label), h('span', { class: 'key-template__what' }, what)), controls);
  const use = (key, words) => button({ size: 'sm', href: `${LIST}/new?template=${key}`, id: `key-template-${key}-use`, 'aria-labelledby': `key-template-${key}-use key-template-${key}`, dataset: { template: key }, onClick: () => pick(key) }, words);
  const entry = (x, words) => row(x, use(x.key, words));
  const own = (x) => row({ key: `saved-${x.id}`, label: x.name, what: cat.fit(x).permissions.length ? opensShort(cat, cat.fit(x).permissions) : t('settings.keys.template.nothing') },
    button({ variant: 'icon', class: 'key-row__remove', 'aria-label': t('settings.keys.template.remove', { name: x.name }), title: t('settings.keys.row.remove'),
      onClick: () => ask({ title: t('settings.keys.template.remove_title', { name: x.name }), text: t('settings.keys.template.remove_text'), yes: t('settings.keys.template.remove_yes'), busy: t('settings.keys.template.removing'), danger: true,
        act: async () => { await api.del(`/keys/templates/${x.id}`); await refresh(); } }) }, icon('trash', 14)),
    use(`saved-${x.id}`, t('settings.keys.start.use')));
  stage(slot, { title: t('settings.keys.start.title'), sub: t('settings.keys.start.sub'),
    body: [full ? callout({ tone: 'warning', body: t('settings.keys.full', { max: full }) }) : null,
      h('h3', { class: 'section-label' }, t('settings.keys.start.templates')),
      h('ul', { class: 'key-templates' }, cat.templates.map((x) => entry(x, t('settings.keys.start.use')))),
      cat.saved.length ? [h('h3', { class: 'section-label' }, t('settings.keys.start.saved')), h('ul', { class: 'key-templates', id: 'key-templates-saved' }, cat.saved.map(own))] : null,
      h('h3', { class: 'section-label' }, t('settings.keys.start.custom')),
      h('ul', { class: 'key-templates' }, entry({ key: 'none', label: t('settings.keys.start.none'), what: t('settings.keys.start.none_what') }, t('settings.keys.start.begin')),
        row({ key: 'import', label: t('settings.keys.start.import'), what: t('settings.keys.start.import_what') }, button({ size: 'sm', id: 'key-import', onClick: importDialog }, t('settings.keys.start.import_do'))))] });
}

// ---------------------------------------------------------------- 2: the form
function fillIn(slot, cat, d) {
  const locked = !!(d.was && isCalendarAlone(d.was.permissions));
  const said = h('p', { class: 'sr-only', role: 'status' });   // what changed somewhere else than under the finger
  const tell = (text) => { said.textContent = ''; requestAnimationFrame(() => { said.textContent = text; }); };

  const name = formField({ id: 'key-name', label: t('settings.keys.name'), autocomplete: 'off', placeholder: t('settings.keys.name_placeholder'), help: t('settings.keys.name_help') });
  name.input.value = d.name;
  name.input.addEventListener('input', () => { d.name = name.input.value; name.setError(''); });

  // ---- what it opens: a row for each thing, as an area, a permission in it, and how far it goes
  const rowsEl = h('ul', { class: 'key-rows' }), rowsErr = h('div'), addSlot = h('div');
  let rowViews = [];
  const taken = (but) => new Set(d.rows.filter((r) => r !== but && r.group).map((r) => r.group));
  const offered = (row) => { const no = taken(row); return cat.groups.filter((g) => !no.has(g.key) && (cat.givable(g).length || g.key === row.group)); };
  const held = (row) => !row.group || cat.givable(cat.group(row.group) || { levels: [] }).some((l) => l.level === row.level);
  const needsEveryone = (row) => !!row.group && held(row) && cat.level(permissionOf(row)).everyone && d.people !== 'everyone';
  /** The area a row is in: its permission's, or the one chosen before any permission is. */
  const areaOf = (row) => (row.group ? (cat.group(row.group) || {}).area || '' : row.area || '');

  function rowView(row, i) {
    const id = `key-row-${i}`;
    const area = select({ class: 'fui-field__input key-row__area', id: `${id}-area`, 'aria-label': t('settings.keys.row.area_n', { n: i + 1 }) });
    const what = select({ class: 'fui-field__input key-row__what', id, 'aria-label': t('settings.keys.row.what', { n: i + 1 }), 'aria-describedby': `${id}-said` });
    const level = select({ class: 'fui-field__input key-row__level', id: `${id}-level` });
    const words = h('div', { class: 'key-row__said', id: `${id}-said` });
    const el = h('li', { class: 'key-row' }, area, what, level,
      locked ? null : button({ variant: 'icon', class: 'key-row__remove', 'aria-label': row.group ? t('settings.keys.row.remove_named', { name: nameOf(row) }) : t('settings.keys.row.remove'), title: t('settings.keys.row.remove'), onClick: () => remove(row) }, icon('x', 14)),
      words);
    const option = (g) => h('option', { value: g.key, selected: g.key === row.group }, g.label);
    function options() {
      const list = offered(row), at = areaOf(row), known = !row.group || !!cat.group(row.group);
      const stuck = locked || (!!row.group && !held(row));
      mount(area, row.group ? null : h('option', { value: '', selected: !at }, t('settings.keys.row.choose')),
        cat.areas.filter((a) => list.some((g) => g.area === a.key)).map((a) => h('option', { value: a.key, selected: a.key === at }, a.label)));
      // Before an area is chosen every permission is offered, under its area: either select may be the first one used.
      mount(what, row.group ? null : h('option', { value: '', selected: true }, t('settings.keys.row.choose')),
        at ? list.filter((g) => g.area === at).map(option)
          : cat.areas.map((a) => { const mine = list.filter((g) => g.area === a.key); return mine.length ? h('optgroup', { label: a.label }, mine.map(option)) : null; }));
      // A permission this page has no words for (a key made by a newer FinStats) is shown as the API writes it.
      if (!known) what.append(h('option', { value: row.group, selected: true }, permissionOf(row)));
      area.disabled = stuck || !known;
      what.disabled = stuck;
    }
    function levels() {
      const g = row.group && cat.group(row.group);
      const can = g && held(row) ? cat.givable(g) : [];
      mount(level, can.length ? can.map((l) => h('option', { value: l.level, selected: l.level === row.level }, cat.levelWord(l.level)))
        : row.group ? h('option', { value: row.level, selected: true }, cat.levelWord(row.level)) : null);
      level.disabled = locked || can.length < 2;
      level.setAttribute('aria-label', g ? t('settings.keys.row.level', { name: g.label }) : t('settings.keys.row.access'));
    }
    function say() {
      mount(words, row.group ? cat.whats(permissionOf(row)).map((text) => h('p', { class: 'fui-field__help' }, text)) : null,
        row.error ? inlineError(`${id}-err`, row.error) : null,
        row.group && !held(row) ? h('p', { class: 'key-row__trouble' }, icon('alert', 14), h('span', null, t('settings.keys.row.not_held'))) : null,
        needsEveryone(row) ? h('div', { class: 'key-row__trouble' }, icon('alert', 14), h('span', null, t('settings.keys.row.needs_everyone', { name: nameOf(row) })),
          button({ size: 'sm', onClick: () => { setPeople('everyone'); tell(t('settings.keys.row.now_everyone')); what.focus(); } }, t('settings.keys.row.make_everyone'))) : null);
    }
    /** After this row's area or permission changed: what every row may still offer, and what this one says. */
    function changed() {
      row.error = null;
      mount(rowsErr); levels(); say();
      for (const v of rowViews) v.options();
      paintAdd();
      if (!locked) el.querySelector('.key-row__remove').setAttribute('aria-label', row.group ? t('settings.keys.row.remove_named', { name: nameOf(row) }) : t('settings.keys.row.remove'));
    }
    area.addEventListener('change', () => {
      row.area = area.value;
      if (row.group && cat.group(row.group).area !== row.area) row.group = null;
      changed();
    });
    what.addEventListener('change', () => {
      row.group = what.value || null;
      const g = row.group && cat.group(row.group);
      if (g) {
        row.area = g.area;
        const can = cat.givable(g);
        if (!can.some((l) => l.level === row.level)) row.level = can[0].level;
      }
      changed();
    });
    level.addEventListener('change', () => { row.level = level.value; say(); });
    options(); levels(); say();
    return { row, el, options, say, focus: () => (what.disabled ? el.querySelector('button')?.focus() : what.focus()) };
  }
  const nameOf = (row) => (cat.group(row.group) ? cat.group(row.group).label : row.group || '');
  function paintRows() { rowViews = d.rows.map(rowView); mount(rowsEl, rowViews.map((v) => v.el)); paintAdd(); }
  function paintAdd() {
    const left = !locked && cat.groups.some((g) => !taken(null).has(g.key) && cat.givable(g).length);
    const full = !left || d.rows.some((r) => !r.group);
    if (addSlot.firstChild && addSlot.firstChild.disabled === full && left) return;   // it keeps the focus it may have
    mount(addSlot, left ? button({ size: 'sm', class: 'key-add', disabled: full, onClick: add }, icon('plus', 13), t('settings.keys.row.add')) : null);
  }
  function add() { d.rows.push(emptyRow()); paintRows(); rowViews[rowViews.length - 1].focus(); tell(t('settings.keys.row.added', { n: d.rows.length })); }
  function remove(row) {
    const i = d.rows.indexOf(row);
    d.rows.splice(i, 1);
    if (!d.rows.length) d.rows.push(emptyRow());
    paintRows();
    rowViews[Math.min(i, rowViews.length - 1)].focus();
    tell(row.group ? t('settings.keys.row.removed', { name: nameOf(row) }) : '');
  }

  // ---- whose data
  const peopleSlot = h('div', { id: 'key-people' }), peopleErr = h('div');
  const PEOPLE = ['me', 'everyone'];
  function paintPeople() {
    if (!cat.mayEveryone) { mount(peopleSlot, h('p', { class: 'fui-field__help' }, t(d.was && d.was.people === 'everyone' ? 'settings.keys.whose.only_me_now' : 'settings.keys.whose.only_me'))); return; }
    const help = h('p', { class: 'fui-field__help', id: 'key-whose-help' }, t(`settings.keys.whose.${d.people}_help`));
    const whoseSel = select({ id: 'key-whose', 'aria-labelledby': 'key-whose-label', 'aria-describedby': 'key-whose-help', onChange: () => { setPeople(whoseSel.value, false); help.textContent = t(`settings.keys.whose.${d.people}_help`); } },
      PEOPLE.map((v) => h('option', { value: v, selected: v === d.people }, t(`settings.keys.whose.${v}`))));
    mount(peopleSlot, whoseSel, help);
  }
  function setPeople(v, redraw = true) { d.people = v; mount(peopleErr); if (redraw) paintPeople(); for (const x of rowViews) x.say(); }

  // ---- from where
  const addressesEl = h('ul', { class: 'key-addresses' });
  const addressCols = columns('key-cols--addresses', t('settings.keys.address.operator'), t('settings.keys.address.value'));
  const addressErr = new Map();   // an address's row → what the server said about it
  const OPS = [['allow', 'is_in'], ['deny', 'is_not_in']];
  function paintAddresses() {
    addressCols.hidden = !d.addresses.length;
    mount(addressesEl, d.addresses.map((a, i) => {
      const id = `key-address-${i}`, bad = addressErr.get(a);
      const input = h('input', { class: 'fui-field__input mono', id, type: 'text', value: a.value, autocomplete: 'off', autocapitalize: 'none', spellcheck: false, placeholder: a.op === 'allow' ? '192.168.1.0/24' : '192.168.1.40',
        'aria-label': t('settings.keys.address.label', { n: i + 1 }), 'aria-invalid': bad ? 'true' : null, 'aria-describedby': bad ? `${id}-err` : 'key-address-help' });
      input.addEventListener('input', () => { a.value = input.value; });
      const op = select({ class: 'fui-field__input key-address__op', id: `${id}-op`, 'aria-label': t('settings.keys.address.op', { n: i + 1 }), onChange: () => { a.op = op.value; } },
        OPS.map(([value, word]) => h('option', { value, selected: value === a.op }, t(`settings.keys.address.${word}`))));
      return h('li', { class: 'key-address' }, op, input,
        button({ variant: 'icon', class: 'key-row__remove', 'aria-label': t('settings.keys.address.remove', { n: i + 1 }), title: t('settings.keys.row.remove'), onClick: () => { d.addresses.splice(i, 1); paintAddresses(); (document.getElementById(`key-address-${Math.min(i, d.addresses.length - 1)}`) || addAddress).focus(); } }, icon('x', 14)),
        bad ? inlineError(`${id}-err`, bad) : null);
    }));
  }
  const addAddress = button({ size: 'sm', class: 'key-add', onClick: () => { d.addresses.push({ op: 'allow', value: '' }); paintAddresses(); document.getElementById(`key-address-${d.addresses.length - 1}`).focus(); } }, icon('plus', 13), t('settings.keys.address.add'));

  // ---- when
  const lengthSlot = h('div'), endSlot = h('div'), startErr = h('div'), endErr = h('div');
  const start = dayField({ id: 'key-starts', label: t('settings.keys.starts'), value: d.startDay, onChange: (day) => { d.startDay = day; mount(startErr); } });
  let end = null;
  function paintEnd() {
    end = dayField({ id: 'key-ends', label: t('settings.keys.ends'), value: d.endDay, onChange: (day) => { d.endDay = day; d.length = day ? 'day' : 'never'; mount(endErr); paintLength(); } });
    mount(endSlot, end.el);
  }
  function paintLength() {
    mount(lengthSlot, chipChoice({ label: t('settings.keys.length.label'), value: d.length,
      options: [...LENGTHS.map(([, key]) => ({ value: key, label: t(`settings.keys.length.${key}`) })), { value: 'never', label: t('settings.keys.length.never') }, { value: 'day', label: t('settings.keys.length.day') }],
      onChange: (v) => {
        d.length = v; mount(endErr);
        const days = LENGTHS.find(([, key]) => key === v);
        if (v !== 'day') { d.endDay = days ? dayAhead(days[0]) : null; paintEnd(); }
      } }));
  }

  // ---- on to the summary
  const formErr = h('div');
  /** What is already known to be wrong, said where it is; the first of it gets the focus. */
  function check() {
    const wrong = [];
    const b = bodyOf(d);
    if (!b.name) { name.setError(t('settings.keys.name_missing')); wrong.push(() => name.input.focus()); }
    if (!b.permissions.length) { mount(rowsErr, inlineError('key-rows-err', t('settings.keys.row.none'))); wrong.push(() => rowViews[0].focus()); }
    for (const v of rowViews) {
      if (!v.row.group && b.permissions.length) { v.row.error = t('settings.keys.row.empty'); v.say(); wrong.push(() => v.focus()); }
      else if (v.row.group && !held(v.row)) wrong.push(() => v.el.querySelector('.key-row__remove').focus());
      else if (needsEveryone(v.row)) wrong.push(() => v.el.querySelector('.key-row__trouble button').focus());
    }
    for (const f of [start, end]) if (f.input.getAttribute('aria-invalid') === 'true') wrong.push(() => f.input.focus());
    const ends = end.input.getAttribute('aria-invalid') === 'true' ? null : d.length === 'day' && !d.endDay ? 'ends_missing' : d.endDay && d.endDay < dayAhead(0) ? 'ends_past' : d.endDay && d.startDay && d.endDay < d.startDay ? 'ends_before' : null;
    if (ends) { mount(endErr, inlineError('key-ends-err', t(`settings.keys.${ends}`))); wrong.push(() => end.input.focus()); }
    if (wrong.length) wrong[0]();
    return !wrong.length;
  }
  /** What the server said when the key was sent, at the field it is about. */
  function refused({ field, message }) {
    const at = (box, focus, id = 'key-field-err') => { mount(box, inlineError(id, message)); return focus; };
    const places = {
      name: () => { name.setError(message); return name.input; },
      permissions: () => at(rowsErr, rowsEl.querySelector('select:not(:disabled), button')),
      people: () => at(peopleErr, peopleSlot.querySelector('select')),
      starts_at: () => at(startErr, start.input), expires_at: () => at(endErr, end.input),
    };
    const op = { ip_allow: 'allow', ip_deny: 'deny' }[field];
    if (op) {
      const rows = d.addresses.filter((a) => a.op === op && a.value.trim());
      const row = rows.find((a) => message.includes(a.value.trim())) || rows[0];
      if (row) { addressErr.set(row, message); paintAddresses(); document.getElementById(`key-address-${d.addresses.indexOf(row)}`).focus(); return; }
    }
    const focus = places[field] ? places[field]() : at(formErr, null);
    if (focus) focus.focus();
  }

  const part = (legend, help, ...body) => h('fieldset', { class: 'key-part' }, h('legend', { class: 'key-part__title', id: legend.id || null }, legend.text || legend), help, body);
  const form = h('form', { class: 'key-form', noValidate: true, id: 'key-form' }, d.note ? callout({ tone: 'warning', body: d.note }) : null, name.el,
    part(t('settings.keys.about.opens'), locked ? callout({ tone: 'info', body: t('settings.keys.calendar_locked') }) : h('p', { class: 'fui-field__help' }, t('settings.keys.row.help')),
      columns('key-cols--rows', t('settings.keys.row.area'), t('settings.keys.row.permission'), t('settings.keys.row.access')), rowsEl, rowsErr, addSlot),
    part({ id: 'key-whose-label', text: t('settings.keys.about.whose') }, null, peopleSlot, peopleErr),
    part(t('settings.keys.about.from'), h('p', { class: 'fui-field__help', id: 'key-address-help' }, t('settings.keys.address.help')), addressCols, addressesEl, h('div', null, addAddress)),
    part(t('settings.keys.about.when'), null, lengthSlot, h('div', { class: 'key-days' }, h('div', null, start.el, startErr), h('div', null, endSlot, endErr))),
    formErr, h('div', { class: 'form-actions key-form__end' }, button({ variant: 'primary', type: 'submit' }, t('settings.keys.to_summary'), icon('chevronRight', 14)), button({ variant: 'ghost', href: LIST }, t('common.cancel'))), said);
  form.addEventListener('submit', (e) => { e.preventDefault(); if (check()) navigate(summaryUrl(d)); });
  paintRows(); paintPeople(); paintAddresses(); paintEnd(); paintLength();
  const tpl = !d.id && cat.templates.find((x) => x.key === d.template);
  stage(slot, { title: d.id ? t('settings.keys.form.edit_title', { name: d.was.name }) : t('settings.keys.form.title'), sub: d.id ? t('settings.keys.form.edit_sub') : tpl || d.from ? t('settings.keys.form.from_template', { name: tpl ? tpl.label : d.from }) : d.template === 'import' ? t('settings.keys.import.filled') : null, body: form });
  if (d.error) { const said_ = d.error; d.error = null; refused(said_); }
}

// ---------------------------------------------------------------- 3: what it comes to
/** Everything a key is, in plain words: a table of its permissions with what each opens, then whose data, from where, and
 *  when it works. `was`: the key as it is now, so what changes is marked. */
export function keyInFull(cat, k, was = null) {
  const now = new Set(k.permissions), before = new Set(was ? was.permissions : []);
  const mark = (text) => (was ? badge({ class: 'key-new' }, text) : null);
  const permission = (p, gone = false) => h('tr', { class: gone ? 'is-gone' : null },
    h('th', { scope: 'row', class: 'key-full__name' }, cat.said(p), gone ? mark(t('settings.keys.summary.removed')) : !before.has(p) ? mark(t('settings.keys.summary.added')) : null),
    h('td', { class: 'key-full__what' }, gone ? null : cat.whats(p).map((what) => h('span', null, what))));
  const changed = (a, b) => (was && a !== b ? mark(t('settings.keys.summary.changed')) : null);
  const where = (x) => fromWhere(x) || t('settings.keys.from.anywhere');
  return h('div', { class: 'key-full' },
    h('table', { class: 'key-table' },
      // In the order of the selector, as the form has them: not a list to sort.
      h('thead', null, h('tr', null, ['settings.keys.row.permission', 'settings.keys.about.opens'].map((c) => h('th', { scope: 'col', dataset: { nosort: '' } }, t(c))))),
      h('tbody', null, cat.sort(now).map((p) => permission(p)), cat.sort([...before].filter((p) => !now.has(p))).map((p) => permission(p, true)))),
    h('dl', { class: 'key-lines' },
      line(t('settings.keys.about.whose'), whose(k), changed(k.people, was && was.people)),
      line(t('settings.keys.about.from'), where(k), changed(where(k), was && where(was))),
      line(t('settings.keys.about.when'), whenWorks(k), changed(whenWorks(k), was && whenWorks(was)))));
}

function summary(slot, cat, d, onMade) {
  const b = bodyOf(d), edit = !!d.id;
  const said = h('p', { class: 'key-note', role: 'status' });
  const save = button({ variant: 'primary', type: 'button' }, icon(edit ? 'check' : 'key', 14), t(edit ? 'settings.keys.summary.save' : 'settings.keys.summary.make'));
  const err = h('div');
  save.addEventListener('click', async () => {
    mount(err); setBusy(save, true, t(edit ? 'settings.common.saving' : 'settings.keys.making'));
    try {
      const made = edit ? await api.put(`/keys/${encodeURIComponent(d.id)}`, b) : await api.post('/keys', b);
      draft = null;
      onMade(made, edit);
      navigate(LIST, { replace: true });
    } catch (e) {
      setBusy(save, false);
      // An error about a field is said at the field: the form is a step back, as it was left.
      if (e.field) { d.error = { field: e.field, message: e.message }; navigate(formUrl(d), { replace: true }); } else mount(err, inlineError('key-err', e.message));
    }
  });
  stage(slot, { title: b.name, sub: t(edit ? 'settings.keys.summary.edit_sub' : 'settings.keys.summary.sub'),
    body: [keyInFull(cat, b, d.was),
      isCalendarAlone(b.permissions) && !edit ? callout({ tone: 'info', body: t('settings.keys.calendar_alone') }) : null,
      h('p', { class: 'fui-field__help' }, t('settings.keys.summary.never_more')),
      err, h('div', { class: 'form-actions key-form__end' }, save, button({ variant: 'ghost', href: formUrl(d) }, t('settings.keys.summary.back')),
        h('span', { class: 'key-form__more' }, button({ size: 'sm', onClick: () => exportDialog(b) }, t('settings.keys.export.button')),
          button({ size: 'sm', onClick: () => saveTemplateDialog(b, (kept) => mount(said, icon('check', 14), t('settings.keys.template.saved', { name: kept.name }))) }, t('settings.keys.template.save_menu')))),
      said] });
}

// ---------------------------------------------------------------- somebody else's key, to an administrator
function lookAt(slot, cat, k, revoke) {
  stage(slot, { title: k.name, sub: t('settings.keys.theirs_sub', { name: k.user_name }),
    body: [troubles(cat, k).map((x) => callout({ tone: x.tone === 'critical' ? 'warning' : x.tone, title: x.label, body: x.why })), keyInFull(cat, k),
      h('div', { class: 'form-actions key-form__end' }, button({ tone: 'danger', onClick: () => revoke(k) }, t('settings.keys.revoke_ask')))] });
}

/** `/settings/keys/new` and `/settings/keys/:id`: the step the address names, with what has been filled in so far. */
export function keyStep(slot, { id, query, cat, keys, full, onMade, revoke, refresh }) {
  if (draft && draft.by !== state.user.id) draft = null;
  const step = query.get('step');
  if (id === 'new') {
    if (draft && draft.id) draft = null;
    const template = query.get('template');
    if (step === 'summary') return draft ? summary(slot, cat, draft, onMade) : navigate(`${LIST}/new`, { replace: true });
    if (!template) return chooseStart(slot, cat, full, refresh);
    // An import is in memory alone: an address opened without it begins again.
    if (template === 'import' && !incoming && !(draft && draft.template === 'import')) return navigate(`${LIST}/new`, { replace: true });
    if (!draft || draft.template !== template) draft = startDraft(cat, template);
    return fillIn(slot, cat, draft);
  }
  const k = keys.find((x) => String(x.id) === id);
  if (!k) return stage(slot, { body: emptyState(t('settings.keys.gone'), t('settings.keys.gone_why')) });
  if (!k.mine) return lookAt(slot, cat, k, revoke);
  if (!draft || String(draft.id) !== id) { if (step) return navigate(`${LIST}/${encodeURIComponent(id)}`, { replace: true }); draft = draftOf(cat, k); }
  return step === 'summary' ? summary(slot, cat, draft, onMade) : fillIn(slot, cat, draft);
}
