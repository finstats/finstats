// FinUI: jump-bar. Where a long page is, in one bar: the part it is at between an arrow to the one before and one to the
// next, and, pressed, every part in a sheet. Where the bar sits, what it sticks to and how the page gets there are the app's.

import { h, icon } from '../../core.js';
import { openSheet } from '../sheet/sheet.js';
import { say } from '../../i18n.js';

// A title, a label or a note may be a node, and is drawn both in the bar and in the list: each draws a copy.
const isNode = (x) => !!x && typeof x === 'object' && !!x.nodeType;
const copy = (x) => (isNode(x) ? x.cloneNode(true) : x);
const text = (x) => (isNode(x) ? x.textContent : String(x ?? ''));

/** jumpBar({ label, groups, value, onPick, newer, older, into }) → { el, show(key), open(), close() }. `groups`: [{ title,
 *  items: [{ key, label, note, mark }] }], in the page's order. `onPick(key)`: an arrow or a row was pressed, and the bar
 *  shows it already. `show(key)` only updates the bar. `into`: what the list opens in instead of the page (openSheet). */
export function jumpBar({ label, groups, value = null, onPick = () => {}, newer = say('jump_bar.previous', 'Previous'), older = say('jump_bar.next', 'Next'), into }) {
  const items = groups.flatMap((g) => g.items);
  let at = 0, sheet = null;
  const pick = (item) => { show(item.key); onPick(item.key); };
  const arrow = (by, name, sign) => h('button', { type: 'button', class: 'fui-jump-bar__step', 'aria-label': name, onClick: () => { const to = items[at + by]; if (to) pick(to); } }, icon(sign, 18));
  const before = arrow(-1, newer, 'chevronLeft'), after = arrow(1, older, 'chevronRight');
  const name = h('span', { class: 'fui-jump-bar__label' }), note = h('span', { class: 'fui-jump-bar__note' });
  const current = h('button', { type: 'button', class: 'fui-jump-bar__open', 'aria-haspopup': 'dialog', onClick: () => open() }, name, note, icon('chevronDown', 16));

  function open() {
    if (!items.length || (sheet && sheet.isOpen)) return;
    let start = null;
    const row = (item) => {
      const here = item === items[at];
      const b = h('button', { type: 'button', class: ['fui-jump-bar__row', here && 'is-at'], 'aria-current': here ? 'true' : null, onClick: () => { sheet.close(); pick(item); } },
        h('span', { class: 'fui-jump-bar__row-label' }, copy(item.label)),
        item.mark ? h('span', { class: 'fui-jump-bar__row-mark' }, item.mark) : null,
        item.note ? h('span', { class: 'fui-jump-bar__row-note' }, copy(item.note)) : null);
      if (here) start = b;
      return b;
    };
    const body = h('div', { class: 'fui-jump-bar__list' }, groups.map((g) => h('section', { class: 'fui-jump-bar__group' },
      g.title ? h('h3', { class: 'fui-jump-bar__title' }, copy(g.title)) : null, g.items.map(row))));
    sheet = openSheet({ title: label, body, start, into });
  }
  function show(key) {
    at = Math.max(0, items.findIndex((i) => i.key === key));
    const item = items[at] || {};
    name.replaceChildren(copy(item.label) ?? '');
    note.replaceChildren(copy(item.note) ?? '');
    current.setAttribute('aria-label', `${label}: ${text(item.label)}`);
    before.disabled = at === 0;
    after.disabled = at >= items.length - 1;
    current.disabled = !items.length;
  }
  show(value);
  return { el: h('div', { class: 'fui-jump-bar' }, before, current, after), show, open, close: () => { if (sheet) sheet.close(); } };
}

const DEMO = [
  { title: 'Quieter evenings', items: [{ key: '3.2.0', label: 'v3.2.0', note: '2 May 2031', mark: 'Running now' }, { key: '3.1.1', label: 'v3.1.1', note: '11 April 2031' }, { key: '3.1.0', label: 'v3.1.0', note: '28 March 2031' }] },
  { title: 'A place for everything', items: [{ key: '3.0.0', label: 'v3.0.0', note: '1 February 2031' }, { key: '2.9.0', label: 'v2.9.0', note: '9 December 2030' }] },
];

export const meta = {
  name: 'jump-bar',
  purpose: 'Says where a long page is, and jumps to any other part of it, where a list beside the page does not fit.',
  use: 'Over a page of many parts in one order (versions, chapters, seasons), below the width where a list of them fits beside it. Call show(key) as the page is scrolled, and go there when onPick asks.',
  avoid: 'Parts of a few words that fit a row (tabs, segmented). Pages that are not one after another (a menu).',
  variants: ['in groups, each with a title', 'one group, without a title', 'a mark on one of them'],
  states: ['at an end: that arrow is disabled', 'the list open, the part it is at marked (is-at, aria-current) and in view'],
  a11y: 'Three buttons: each arrow is named by newer and older, the middle one by label and where it is, with aria-haspopup="dialog". The list is the sheet’s dialog: Tab stays inside, Esc closes it, and the focus goes back to the bar.',
  props: {
    'jumpBar({ label, groups, value, onPick, newer, older, into })': 'groups: [{ title, items: [{ key, label, note, mark }] }]; title, label and note are text or nodes; into is what the list opens in instead of the page',
    '→ { el, show(key), open(), close() }': 'show only updates the bar; open and close are the list’s',
  },
  playground: {
    controls: [
      { key: 'groups', label: 'In groups', on: true },
      { key: 'mark', label: 'A mark', on: true },
    ],
    render: (o) => {
      const groups = DEMO.map((g) => ({ ...g, items: g.items.map((i) => ({ ...i, mark: o.mark ? i.mark : null })) }));
      return h('div', { class: 'fui-jump-bar__demo' }, jumpBar({ label: 'Versions', groups: o.groups ? groups : [{ items: groups.flatMap((g) => g.items) }], value: '3.1.1' }).el);
    },
  },
};
