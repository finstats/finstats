// The update screen. While a version brings the database up to date, every address answers with this page
// (`update.rs`): the steps, how far each is, and the time left once there is a rate to work it out from. It asks the
// server where the update is twice a second, and when FinStats is back it opens the page that was asked for, by
// itself. Counts (how many plays, how large the copy) are only in the answer of somebody who was signed in.
//
// It is shown before anything else of FinStats can be relied on, so it is a script of its own that makes its few
// elements by hand: no React, and no request but for the words and the numbers.

import { iconShapes, type IconName } from '@/finui/icons';
import { lang, loadLanguage, t } from '@/lib/i18n';

const STEPS = ['copy', 'server', 'plays', 'library', 'accounts', 'indexes', 'check'] as const;
const PLAYS = STEPS.indexOf('plays');
const ASK_EVERY = 500;
// How long "Your database is ready" stands before the page opens, so it is read and not a flash.
const READY_FOR = 1500;

type StepKey = typeof STEPS[number];
type StepState = 'waiting' | 'running' | 'done' | 'failed';
interface Step {
  key: StepKey;
  state: StepState;
  /** How far it is, from 0 to 1. */
  fraction?: number;
  seconds?: number;
  done?: number;
  of?: number;
  /** Plays a second, as they move. */
  rate?: number;
}
/** What `/api/update` answers. */
interface Update {
  state: 'running' | 'done' | 'failed';
  from?: string | null;
  to: string;
  share: number;
  steps: Step[];
  weights?: number[];
  plays?: number;
  started_at: number;
  finished_at?: number | null;
  elapsed_s: number;
  failed?: { kind: string; said?: string; needs_bytes?: number; free_bytes?: number };
}

// ---------------------------------------------------------------- the time left

interface Sample { at: number; share: number }

/** The time left, from how fast the whole has moved since the plays began: nothing before there is a rate. */
export function timeLeft(samples: Sample[], now: number): number | null {
  const first = samples[0], last = samples.at(-1);
  if (!first || !last) return null;
  const moved = last.share - first.share, took = last.at - first.at;
  if (moved <= 0 || took < 3000) return null;
  return Math.max(0, (1 - last.share) * (took / moved) - (now - last.at)) / 1000;
}

/** How the time left is said: about so many minutes, about so many seconds to the nearest ten, or a few seconds. */
export function sayLeft(seconds: number): string {
  if (seconds > 90) return t('update.eta.about_min', { n: Math.round(seconds / 60) });
  if (seconds > 15) return t('update.eta.about_s', { n: Math.ceil(seconds / 10) * 10 });
  return t('update.eta.seconds');
}

/** How long something took or has taken: 38 s, 6 min 14 s. */
function took(seconds = 0): string {
  const s = Math.max(0, Math.round(seconds));
  return s < 60 ? t('update.s', { s }) : t('update.min_s', { min: Math.floor(s / 60), s: s % 60 });
}

// ---------------------------------------------------------------- elements

const within1 = (share = 0) => Math.max(0, Math.min(1, share));

function element<Tag extends keyof HTMLElementTagNameMap>(tag: Tag, className: string, ...inside: (Node | string)[]): HTMLElementTagNameMap[Tag] {
  const el = document.createElement(tag);
  if (className) el.className = className;
  el.append(...inside);
  return el;
}

function setAttributes<El extends Element>(el: El, attributes: Record<string, string>): El {
  for (const [name, value] of Object.entries(attributes)) el.setAttribute(name, value);
  return el;
}

/** FinUI's icon, drawn as its <Icon> draws it. */
function icon(name: IconName, size: number, className = ''): SVGSVGElement {
  const make = (tag: string, attributes: Record<string, string>) =>
    setAttributes(document.createElementNS('http://www.w3.org/2000/svg', tag), attributes);
  const svg = make('svg', {
    viewBox: '0 0 24 24', width: String(size), height: String(size), fill: 'none',
    stroke: 'currentColor', 'stroke-width': '1.75', 'stroke-linecap': 'round', 'stroke-linejoin': 'round',
    'aria-hidden': 'true', class: `icon ${className}`.trim(), 'data-icon': name,
  }) as SVGSVGElement;
  svg.append(...iconShapes(name).map(({ tag, attributes }) => make(tag, attributes)));
  return svg;
}

/** The mark, one file per theme (update.css shows the one that fits). */
function logo(size: number): HTMLElement {
  const mark = (theme: string) => {
    const img = element('img', `brand-logo-${theme}`);
    Object.assign(img, { src: `/assets/mark-${theme}.svg`, width: size, height: size, alt: '', decoding: 'async' });
    return img;
  };
  return element('span', 'brand-logo', mark('light'), mark('dark'));
}

const note = (name: IconName, text: string) => element('div', 'update-note', icon(name, 16), element('span', '', text));

/** A step's mark: what it is doing, as a picture with a name. */
function markOf(state: StepState): Element {
  const marks: Record<StepState, () => Element> = {
    done: () => icon('check', 18),
    running: () => element('span', 'fui-spinner'),
    waiting: () => element('span', 'update-step__dot'),
    failed: () => icon('x', 18),
  };
  const mark = marks[state]();
  setAttributes(mark, { role: 'img', 'aria-label': t(`update.state.${state}`) });
  return mark;
}

/** What went wrong, as FinUI's callout draws it, with a way to try again. */
function failure(title: string, words: string, again: { label: string; disabled: boolean; onClick: () => void }): HTMLElement {
  const button = element('button', 'fui-button fui-button--primary', again.label);
  button.type = 'button';
  button.disabled = again.disabled;
  button.addEventListener('click', again.onClick);
  const callout = element('div', 'fui-callout fui-callout--critical',
    icon('alert', 16, 'fui-callout__icon'),
    element('div', 'fui-callout__words', element('p', 'fui-callout__title', title), element('div', 'fui-callout__body', words)),
    element('div', 'fui-callout__action', button));
  callout.setAttribute('role', 'alert');
  return callout;
}

/** A step's row in the list, and its part of the bar. */
function stepRow(key: StepKey) {
  const fill = element('span', 'update-bar__fill');
  const mark = element('span', 'update-step__mark');
  const meta = element('span', 'update-step__meta');
  const inner = element('span', 'update-step__fill');
  const name = element('span', 'update-step__name', t(`update.steps.${key}.name`));
  const detail = element('div', 'update-step__detail', t(`update.steps.${key}.detail`));
  const row = element('li', 'update-step',
    element('div', 'update-step__row', mark, name, meta),
    element('div', 'update-step__more', detail, element('div', 'update-step__track', inner)));
  return { key, part: element('div', 'update-bar__part', fill), fill, row, mark, meta, inner, state: null as StepState | null };
}

// ---------------------------------------------------------------- the page

async function main(root: HTMLElement) {
  await loadLanguage();
  // Only now: it reads the language as it loads.
  const { bytes, clockTime, num } = await import('@/lib/format');
  document.title = t('update.page_title');

  const versions = element('div', 'update-versions');
  const title = element('h1', 'update-title');
  const lead = element('p', 'update-lead');
  const now = element('div', 'update-now');
  const failed = element('div', 'update-failure');
  const bar = element('div', 'update-bar');
  const left = element('div', '');
  const right = element('div', '');
  const notes = element('div', 'update-notes');
  const steps = STEPS.map(stepRow);

  setAttributes(bar, { role: 'progressbar', 'aria-label': t('update.bar_label'), 'aria-valuemin': '0', 'aria-valuemax': '100' });
  bar.append(...steps.map((s) => s.part));
  root.replaceChildren(element('div', 'update-page',
    element('div', 'update-top', element('div', 'update-brand', logo(26), 'FinStats'), versions),
    title, lead, now, failed, bar,
    element('div', 'update-caption', left, right),
    element('ol', 'update-steps', ...steps.map((s) => s.row)),
    notes));

  const clock = (seconds: number) => clockTime(new Date(seconds * 1000));

  /** What stands beside a step's name: how long it took, how far it is, or how much there is to do. */
  function metaOf(key: StepKey, step: Step, stopped: boolean): string {
    // The copy and the reading of the file are counted in bytes, everything else in rows.
    const amount = key === 'copy' || key === 'server' ? bytes : num;
    const far = step.of != null && step.of > 1 ? t('update.of', { done: amount(step.done), total: amount(step.of) }) : '';
    if (step.state === 'done') return took(step.seconds);
    if (step.state === 'running') return far;
    if (step.state === 'failed') return far ? t('update.stopped_at', { where: far }) : t('update.stopped');
    return stopped ? t('update.not_run') : '';
  }

  function drawStep(step: Step, i: number, u: Update) {
    const s = steps[i];
    if (!s) return;
    s.fill.style.width = s.inner.style.width = `${(within1(step.fraction) * 100).toFixed(1)}%`;
    s.part.style.flexGrow = String(Math.max(1, Math.round((u.weights?.[i] || 0) * 1000)));
    s.part.classList.toggle('is-failed', step.state === 'failed');
    s.meta.textContent = metaOf(s.key, step, u.state === 'failed');
    if (s.state === step.state) return;
    s.state = step.state;
    s.row.className = `update-step is-${step.state}`;
    s.row.setAttribute('aria-current', step.state === 'running' ? 'step' : 'false');
    s.mark.replaceChildren(markOf(step.state));
  }

  let samples: Sample[] = [];
  let shown: string | null = null;   // what the page says now, so it is only said again when it is something else
  let retrying = false, opening = false, leaving = false;
  const says = (what: string) => { const isNew = shown !== what; shown = what; return isNew; };

  const percentNow = element('span', 'update-percent__n');
  const etaNow = element('div', 'update-eta__value');
  const etaNote = element('div', 'update-eta__note');

  function drawRunning(u: Update, percent: number, at: number) {
    if (says('running')) {
      title.textContent = t('update.title_running');
      lead.textContent = t('update.lead_running', { version: u.to });
      failed.replaceChildren();
      now.replaceChildren(
        element('div', 'update-percent', percentNow, element('small', '', '%')),
        element('div', 'update-eta', element('div', 'update-eta__label', t('update.time_left')), etaNow, etaNote));
      notes.replaceChildren(note('shield', t('update.note_copy')), note('monitor', t('update.note_tab')));
    }
    // A rate there is only once the plays move: the copy before them says nothing about how fast they will.
    const plays = u.steps[PLAYS];
    if (plays && plays.state !== 'waiting') samples = [...samples, { at: Date.now(), share: within1(u.share) }].slice(-240);
    const seconds = timeLeft(samples, Date.now());
    percentNow.textContent = String(percent);
    etaNow.textContent = seconds == null ? t('update.eta.working') : sayLeft(seconds);
    etaNote.textContent = seconds == null ? t('update.eta.note_waiting') : rateOf(plays) ?? t('update.eta.note_measured');
    left.textContent = t('update.step_of', { n: at + 1, total: STEPS.length, name: t(`update.steps.${STEPS[at]}.name`) });
    right.textContent = t('update.started', { time: clock(u.started_at), duration: took(u.elapsed_s) });
  }

  /** "12,300 plays a second", to the nearest hundred once there are thousands. */
  function rateOf(plays?: Step): string | null {
    if (plays?.state !== 'running' || !plays.rate) return null;
    return t('update.eta.note_rate', { n: num(plays.rate >= 1000 ? Math.round(plays.rate / 100) * 100 : plays.rate) });
  }

  function drawDone(u: Update) {
    if (!says('done')) return;
    title.textContent = t('update.title_done');
    lead.textContent = u.plays != null ? t('update.lead_done_counted', { n: num(u.plays) }) : t('update.lead_done');
    failed.replaceChildren();
    now.replaceChildren(element('div', '',
      element('div', 'update-took__label', t('update.took')),
      element('div', 'update-took__value', took(u.elapsed_s))));
    notes.replaceChildren(note('shield', t('update.note_done')));
    left.textContent = t('update.all_done', { total: STEPS.length });
    right.textContent = t('update.finished', { from: clock(u.started_at), to: clock(u.finished_at || u.started_at) });
    // FinStats is starting behind this page: it opens by itself, nothing to press.
    setTimeout(() => { opening = true; }, READY_FOR);
  }

  function drawFailed(u: Update, at: number) {
    samples = [];
    const { kind, said = '', needs_bytes: needs, free_bytes: free } = u.failed ?? { kind: 'other' };
    if (!says(`${kind}|${said}|${retrying}`)) return;
    title.textContent = t('update.title_failed');
    lead.textContent = t('update.lead_failed');
    now.replaceChildren();
    const again = { label: retrying ? t('common.trying_again') : t('common.try_again'), disabled: retrying, onClick: retry };
    failed.replaceChildren(kind === 'disk'
      ? failure(t('update.failed.disk.title'), roomWords(needs, free), again)
      : failure(t('update.failed.other.title'), [t('update.failed.other.body'), said].filter(Boolean).join(' '), again));
    notes.replaceChildren();
    left.textContent = t('update.stopped_step', { n: at + 1, total: STEPS.length, name: t(`update.steps.${STEPS[at]}.name`) });
    right.textContent = t('update.stopped_times', { from: clock(u.started_at), to: clock(u.finished_at || u.started_at) });
  }

  function roomWords(needs?: number, free?: number): string {
    if (needs && free != null) return t('update.failed.disk.body_free', { size: bytes(needs), free: bytes(free) });
    return t('update.failed.disk.body', { size: needs ? bytes(needs) : t('update.failed.disk.as_much') });
  }

  function draw(u: Update) {
    versions.textContent = u.from && u.from !== u.to ? `${u.from} → ${u.to}` : u.to;
    const percent = u.state === 'done' ? 100 : Math.min(99, Math.floor(within1(u.share) * 100));
    bar.setAttribute('aria-valuenow', String(percent));
    u.steps.forEach((step, i) => drawStep(step, i, u));

    const at = Math.max(0, u.steps.findIndex((s) => s.state === 'running' || s.state === 'failed'));
    if (u.state === 'running') drawRunning(u, percent, at);
    else if (u.state === 'done') drawDone(u);
    else if (u.state === 'failed') drawFailed(u, at);
  }

  async function retry() {
    retrying = true;
    try {
      await fetch('/api/update/retry', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: '{}' });
    } catch { /* asked again below */ }
    setTimeout(() => { retrying = false; }, 3000);
  }

  function leave() {
    if (leaving) return;
    leaving = true;
    location.reload();
  }

  async function ask(): Promise<void> {
    try {
      const answer = await fetch('/api/update', { headers: { Accept: 'application/json' }, cache: 'no-store' });
      // FinStats itself answers there now: the update is over and the app is up.
      if (answer.status === 404) return leave();
      if (answer.ok) draw(await answer.json());
    } catch { /* between the update's server and FinStats' own: asked again */ }
    if (opening) {
      try {
        const status = await fetch('/api/status', { cache: 'no-store' });
        if (status.ok && !(await status.json()).updating) return leave();
      } catch { /* not up yet */ }
    }
    setTimeout(ask, ASK_EVERY);
  }
  document.documentElement.lang = lang();
  void ask();
}

const root = typeof document === 'undefined' ? null : document.getElementById('update');
if (root) void main(root);
