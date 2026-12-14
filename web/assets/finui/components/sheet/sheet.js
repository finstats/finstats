// FinUI: sheet. A panel that slides up from the bottom of a phone, with a handle to drag: a tap on it, a flick down or a
// drag past half its height closes it. On a wider window the same sheet has a head with its title and a × instead. The
// handle is the phone menu's too (mobile-nav), so every sheet is dragged by the same rules (plan.js).

import { h, icon } from '../../core.js';
import { button } from '../button/button.js';
import { letGo, speed, startAt } from './plan.js';
import { say } from '../../i18n.js';

const FOCUSABLE = 'a[href], button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';
const SLIDE = 300;   // ms, as sheet.css moves it
const nothing = () => {};

/** The handle of a sheet, which follows the finger: a tap calls `tap`; a flick down or a drag past half its height
 *  (plan.js' letGo) `down`; a drag up `up`, and without one the sheet gives a little and goes back. */
export function handle(sheet, { up = null, down = nothing, tap = nothing } = {}) {
  const b = h('button', { type: 'button', class: 'fui-sheet__grab', 'aria-label': say('sheet.close', 'Close') }, h('span', { class: 'fui-sheet__grab-bar' }));
  let y0 = null, dy = 0, dragged = false, moves = [];
  b.addEventListener('pointerdown', (e) => { y0 = e.clientY; dy = 0; dragged = false; moves = [{ y: y0, t: e.timeStamp }]; b.setPointerCapture(e.pointerId); sheet.classList.add('is-dragging'); });
  b.addEventListener('pointermove', (e) => { if (y0 == null) return; dy = e.clientY - y0; dragged ||= Math.abs(dy) >= 5; moves.push({ y: e.clientY, t: e.timeStamp }); sheet.style.translate = `0 ${dy < 0 ? (up ? dy : dy / 4) : dy}px`; });
  const end = (e) => {
    if (y0 == null) return;
    y0 = null; sheet.classList.remove('is-dragging'); sheet.style.translate = '';
    if (e.type === 'pointercancel') return;   // the browser took the touch: nobody let go
    if (!dragged) tap(); else if (dy < -50 && up) up(); else if (letGo(dy, sheet.offsetHeight, speed(moves, e.timeStamp)) === 'away') down();
  };
  b.addEventListener('pointerup', end);
  b.addEventListener('pointercancel', end);
  // A click that no pointer made (the keyboard): the pointer's own ends above, so this only answers Enter and Space.
  b.addEventListener('click', (e) => { if (e.detail === 0) tap(); });
  return b;
}

const opened = new WeakMap();   // what holds sheets → the ones open in it, the top one last
/** openSheet({ title, body, onClose, start, into }) → { el, close, isOpen }. `start`: an element in `body` to have in view
 *  when it opens. `onClose` is told once, when the sheet is gone. `into`: a positioned element to open in instead of the
 *  page (a gallery's frame): a phone whatever the window's width, which answers only the keys pressed inside it. Opened in
 *  one that is not on a page yet, it stands open at once and leaves the focus where it is. */
export function openSheet({ title, body, onClose, start = null, into = document.body }) {
  const page = () => into.ownerDocument;   // asked each time: a preview is built in one document and moved to another
  const contained = into !== page().body, live = into.isConnected;
  const trigger = live ? page().activeElement : null;
  const bodyEl = h('div', { class: 'fui-sheet__body' }, body);
  const el = h('div', { class: 'fui-sheet', role: 'dialog', 'aria-modal': 'true', 'aria-label': title, tabindex: '-1' });
  el.append(handle(el, { down: close, tap: close }),
    h('div', { class: 'fui-sheet__head' }, h('h2', { class: 'fui-sheet__title' }, title), button({ variant: 'icon', 'aria-label': say('sheet.close', 'Close'), onClick: () => close() }, icon('x', 16))),
    bodyEl);
  const layer = h('div', { class: ['fui-sheet__layer', contained && 'fui-sheet__layer--contained'] }, h('div', { class: 'fui-sheet__scrim', onClick: () => close() }), el);
  if (!opened.has(into)) opened.set(into, []);
  const open = opened.get(into);
  // On the window, so before a dialog or a menu under it, which listen on the document; one above it holds the focus.
  const keys = contained ? into : page().defaultView;
  let isOpen = true;

  function close() {
    if (!isOpen) return;
    isOpen = false;
    open.splice(open.indexOf(el), 1);
    keys.removeEventListener('keydown', onKey, true);
    layer.classList.remove('is-open');
    if (!contained && !open.length) page().documentElement.classList.remove('fui-sheet--locked');
    if (trigger && trigger.isConnected && trigger.focus) trigger.focus({ preventScroll: true });
    // A timer, not transitionend: without motion there is no transition to end.
    setTimeout(() => { layer.remove(); if (onClose) onClose(); }, matchMedia('(prefers-reduced-motion: reduce)').matches ? 0 : SLIDE);
  }
  function onKey(e) {
    if (open[open.length - 1] !== el) return;
    const at = page().activeElement, within = at && at.closest && at.closest('[aria-modal="true"]');
    if (within && within !== el) return;
    if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); close(); return; }
    if (e.key !== 'Tab') return;
    const order = [...el.querySelectorAll(FOCUSABLE)].filter((x) => x.getClientRects().length);
    if (!order.length) return;
    const i = order.indexOf(at);
    if (e.shiftKey && i <= 0) { e.preventDefault(); order[order.length - 1].focus(); }
    else if (!e.shiftKey && (i === -1 || i === order.length - 1)) { e.preventDefault(); order[0].focus(); }
  }
  function toStart() {
    if (!start) return;
    const row = start.getBoundingClientRect();
    bodyEl.scrollTop = startAt({ top: row.top - bodyEl.getBoundingClientRect().top + bodyEl.scrollTop, height: row.height }, bodyEl.clientHeight);
  }

  into.append(layer);
  open.push(el);
  keys.addEventListener('keydown', onKey, true);
  if (!contained) page().documentElement.classList.add('fui-sheet--locked');
  if (live) {
    toStart();
    el.focus({ preventScroll: true });
    // Laid out once below the edge, so that the next frame slides it from there.
    el.getBoundingClientRect();
    requestAnimationFrame(() => { if (isOpen) layer.classList.add('is-open'); });
  } else {
    layer.classList.add('is-open');
    requestAnimationFrame(toStart);
  }
  return { el, close, get isOpen() { return isOpen; } };
}

export const meta = {
  name: 'sheet',
  purpose: 'Slides a panel up from the bottom of a phone, where the thumb can drag it away again.',
  use: 'A list to choose from or a few details on a phone, over the page they belong to. start names the row to have in view when it opens. handle alone for a sheet an app draws itself.',
  avoid: 'A panel from a side, or one with actions at its foot (drawer). A question that needs an answer before anything else (modal).',
  variants: ['a phone: a handle to drag', 'a wider window: a head with the title and a ×, at most 560 px wide'],
  states: ['is-open', 'is-dragging: it follows the finger, without a transition', 'closing (slides away, already gone for the pointer)'],
  a11y: 'role="dialog" aria-modal="true", named by its title; Tab stays inside; Esc closes only the top one and stops there; the focus goes to the panel, and back to what opened it, without scrolling anything. The handle is a button, so Enter and Space close it too.',
  props: {
    'openSheet({ title, body, onClose, start, into })': '→ { el, close, isOpen }: el is the panel; onClose is told once, when the sheet is gone; start is an element in body to show in the middle; into is a positioned element to open in instead of the page (a phone’s frame)',
    'handle(sheet, { up, down, tap })': 'the button that drags a sheet: up for one that can grow, down when it is let go to leave, tap for a press',
  },
  playground: {
    controls: [
      { key: 'long', label: 'A long body', on: true },
      { key: 'start', label: 'Open at the one chosen', on: true },
    ],
    render: (o) => {
      const at = o.long ? 20 : 1;
      const open = (into) => {
        const rows = Array.from({ length: o.long ? 30 : 3 }, (_, i) => h('p', null, i === at && o.start ? `Episode ${i + 1}, the one chosen` : `Episode ${i + 1}`));
        openSheet({ title: 'Low Orbit', body: rows, start: o.start ? rows[at] : null, into });
      };
      // Open in a phone's frame to look at, and a button that opens it over the page.
      const phone = h('div', { class: 'fui-sheet__demo-frame' }, button({ size: 'sm', onClick: () => open(phone) }, 'Open it here'));
      open(phone);
      return h('div', { class: 'fui-sheet__demo' }, phone, button({ onClick: () => open() }, 'Open it over the page'));
    },
  },
};
