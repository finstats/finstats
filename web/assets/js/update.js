// The update screen. While a version brings the database up to date, every address answers with this page
// (`update.rs`): the steps, how far each is, and the time left once there is a rate to work it out from. It asks the
// server where the update is twice a second, and when FinStats is back it opens the page that was asked for, by
// itself. Counts (how many plays, how large the copy) are only in the answer of somebody who was signed in.

import { loadLanguage, t, lang } from './i18n.js';

const STEPS = ['copy', 'server', 'plays', 'library', 'accounts', 'indexes', 'check'];
const ASK_EVERY = 500;
// How long "Your database is ready" stands before the page opens, so it is read and not a flash.
const READY_FOR = 1500;

/** The time left, from how fast the whole has moved since the plays began: nothing before there is a rate. */
export function timeLeft(samples, now) {
  if (samples.length < 2) return null;
  const first = samples[0], last = samples[samples.length - 1];
  const moved = last.share - first.share, took = last.at - first.at;
  if (moved <= 0 || took < 3000) return null;
  return Math.max(0, (1 - last.share) * (took / moved) - (now - last.at)) / 1000;
}

/** How the time left is said: about so many minutes, about so many seconds to the nearest ten, or a few seconds. */
export function sayLeft(seconds) {
  if (seconds > 90) return t('update.eta.about_min', { n: Math.round(seconds / 60) });
  if (seconds > 15) return t('update.eta.about_s', { n: Math.ceil(seconds / 10) * 10 });
  return t('update.eta.seconds');
}

async function main() {
  await loadLanguage();
  // Only now: these read the catalogue as they load.
  const { h, icon, bytes, num, logo, clockTime } = await import('./dom.js');
  const { button } = await import('../finui/components/button/button.js');
  const { callout } = await import('../finui/components/callout/callout.js');
  document.documentElement.lang = lang();
  document.title = t('update.page_title');
  const root = document.getElementById('update');

  const el = {
    versions: h('div', { class: 'update-versions' }),
    title: h('h1', { class: 'update-title' }),
    lead: h('p', { class: 'update-lead' }),
    now: h('div', { class: 'update-now' }),
    failure: h('div', { class: 'update-failure' }),
    bar: h('div', { class: 'update-bar', role: 'progressbar', 'aria-label': t('update.bar_label'), 'aria-valuemin': '0', 'aria-valuemax': '100' }),
    left: h('div'),
    right: h('div'),
    notes: h('div', { class: 'update-notes' }),
  };
  const parts = STEPS.map((key) => {
    const fill = h('span', { class: 'update-bar__fill' });
    const part = h('div', { class: 'update-bar__part' }, fill);
    const mark = h('span', { class: 'update-step__mark' });
    const meta = h('span', { class: 'update-step__meta' });
    const inner = h('span', { class: 'update-step__fill' });
    const row = h('li', { class: 'update-step' },
      h('div', { class: 'update-step__row' }, mark, h('span', { class: 'update-step__name' }, t(`update.steps.${key}.name`)), meta),
      h('div', { class: 'update-step__more' }, h('div', { class: 'update-step__detail' }, t(`update.steps.${key}.detail`)), h('div', { class: 'update-step__track' }, inner)));
    return { key, fill, part, mark, meta, inner, row, state: null };
  });
  el.bar.append(...parts.map((p) => p.part));
  root.replaceChildren(h('div', { class: 'update-page' },
    h('div', { class: 'update-top' }, h('div', { class: 'update-brand' }, logo(26), 'FinStats'), el.versions),
    el.title, el.lead, el.now, el.failure, el.bar,
    h('div', { class: 'update-caption' }, el.left, el.right),
    h('ol', { class: 'update-steps' }, parts.map((p) => p.row)),
    el.notes));

  const clock = (seconds) => clockTime(new Date(seconds * 1000));
  /** How long something took or has taken: 38 s, 6 min 14 s. */
  const took = (seconds) => {
    const s = Math.max(0, Math.round(seconds || 0));
    return s < 60 ? t('update.s', { s }) : t('update.min_s', { min: Math.floor(s / 60), s: s % 60 });
  };
  const note = (name, text) => h('div', { class: 'update-note' }, icon(name, 16), h('span', null, text));
  const MARK = {
    done: () => icon('check', 18),
    running: () => h('span', { class: 'fui-spinner' }),
    waiting: () => h('span', { class: 'update-step__dot' }),
    failed: () => icon('x', 18),
  };
  /** What stands beside a step's name: how long it took, how far it is, or how much there is to do. */
  const metaOf = (s, state) => {
    const counted = s.of != null && s.of > 1;
    // The copy and the reading of the file are counted in bytes, everything else in rows.
    const amount = (n) => (s.key === 'copy' || s.key === 'server' ? bytes(n) : num(n));
    if (s.state === 'done') return took(s.seconds);
    if (s.state === 'running') return counted ? t('update.of', { done: amount(s.done), total: amount(s.of) }) : '';
    if (s.state === 'failed') return counted ? t('update.stopped_at', { where: t('update.of', { done: amount(s.done), total: amount(s.of) }) }) : t('update.stopped');
    return state === 'failed' ? t('update.not_run') : '';
  };

  let samples = [], shown = null, retrying = false, leaving = false;
  const leave = () => { if (!leaving) { leaving = true; location.reload(); } };

  function draw(u) {
    const state = u.state;
    el.versions.textContent = u.from && u.from !== u.to ? `${u.from} → ${u.to}` : u.to;
    const share = Math.max(0, Math.min(1, u.share || 0));
    const percent = state === 'done' ? 100 : Math.min(99, Math.floor(share * 100));
    el.bar.setAttribute('aria-valuenow', String(percent));
    const current = Math.max(0, u.steps.findIndex((s) => s.state === 'running' || s.state === 'failed'));
    u.steps.forEach((s, i) => {
      const p = parts[i];
      if (!p) return;
      const width = `${(Math.max(0, Math.min(1, s.fraction || 0)) * 100).toFixed(1)}%`;
      p.fill.style.width = width;
      p.inner.style.width = width;
      p.part.style.flexGrow = String(Math.max(1, Math.round((u.weights?.[i] || 0) * 1000)));
      p.part.classList.toggle('is-failed', s.state === 'failed');
      if (p.state !== s.state) {
        p.state = s.state;
        p.row.className = `update-step is-${s.state}`;
        p.row.setAttribute('aria-current', s.state === 'running' ? 'step' : 'false');
        const m = MARK[s.state]();
        m.setAttribute?.('role', 'img');
        m.setAttribute?.('aria-label', t(`update.state.${s.state}`));
        p.mark.replaceChildren(m);
      }
      p.meta.textContent = metaOf({ ...s, key: p.key }, state);
    });

    if (state === 'running') {
      // A rate there is only once the plays move: the copy before them says nothing about how fast they will.
      if (u.steps[2] && u.steps[2].state !== 'waiting') samples.push({ at: Date.now(), share });
      if (samples.length > 240) samples = samples.slice(-240);
      const left = timeLeft(samples, Date.now());
      const plays = u.steps[2];
      const rate = plays && plays.state === 'running' && plays.rate ? t('update.eta.note_rate', { n: num(plays.rate >= 1000 ? Math.round(plays.rate / 100) * 100 : Math.round(plays.rate)) }) : null;
      if (shown !== 'running') {
        shown = 'running';
        el.title.textContent = t('update.title_running');
        el.lead.textContent = t('update.lead_running', { version: u.to });
        el.failure.replaceChildren();
        el.now.replaceChildren(
          h('div', { class: 'update-percent' }, h('span', { class: 'update-percent__n' }), h('small', null, '%')),
          h('div', { class: 'update-eta' }, h('div', { class: 'update-eta__label' }, t('update.time_left')), h('div', { class: 'update-eta__value' }), h('div', { class: 'update-eta__note' })));
        el.notes.replaceChildren(note('shield', t('update.note_copy')), note('monitor', t('update.note_tab')));
      }
      el.now.querySelector('.update-percent__n').textContent = String(percent);
      el.now.querySelector('.update-eta__value').textContent = left == null ? t('update.eta.working') : sayLeft(left);
      el.now.querySelector('.update-eta__note').textContent = left == null ? t('update.eta.note_waiting') : rate || t('update.eta.note_measured');
      el.left.textContent = t('update.step_of', { n: current + 1, total: STEPS.length, name: t(`update.steps.${STEPS[current]}.name`) });
      el.right.textContent = t('update.started', { time: clock(u.started_at), duration: took(u.elapsed_s) });
    } else if (state === 'done') {
      if (shown !== 'done') {
        shown = 'done';
        el.title.textContent = t('update.title_done');
        el.lead.textContent = u.plays != null ? t('update.lead_done_counted', { n: num(u.plays) }) : t('update.lead_done');
        el.failure.replaceChildren();
        el.now.replaceChildren(h('div', null, h('div', { class: 'update-took__label' }, t('update.took')), h('div', { class: 'update-took__value' }, took(u.elapsed_s))));
        el.notes.replaceChildren(note('shield', t('update.note_done')));
        el.left.textContent = t('update.all_done', { total: STEPS.length });
        el.right.textContent = t('update.finished', { from: clock(u.started_at), to: clock(u.finished_at || u.started_at) });
        // FinStats is starting behind this page: it opens by itself, nothing to press.
        setTimeout(() => { opening = true; }, READY_FOR);
      }
    } else if (state === 'failed') {
      samples = [];
      const kind = u.failed?.kind === 'disk' ? 'disk' : 'other';
      const key = `${kind}|${u.failed?.said || ''}|${retrying}`;
      if (shown !== key) {
        shown = key;
        el.title.textContent = t('update.title_failed');
        el.lead.textContent = t('update.lead_failed');
        el.now.replaceChildren();
        const again = button({ variant: 'primary', disabled: retrying, onClick: retry }, retrying ? t('common.trying_again') : t('common.try_again'));
        const room = u.failed?.needs_bytes && u.failed?.free_bytes != null ? t('update.failed.disk.body_free', { size: bytes(u.failed.needs_bytes), free: bytes(u.failed.free_bytes) })
          : t('update.failed.disk.body', { size: u.failed?.needs_bytes ? bytes(u.failed.needs_bytes) : t('update.failed.disk.as_much') });
        const body = [kind === 'disk' ? room : t('update.failed.other.body'), kind === 'disk' ? null : u.failed?.said].filter(Boolean).join(' ');
        el.failure.replaceChildren(callout({ tone: 'critical', title: t(`update.failed.${kind}.title`), body, action: again }));
        el.notes.replaceChildren();
        el.left.textContent = t('update.stopped_step', { n: current + 1, total: STEPS.length, name: t(`update.steps.${STEPS[current]}.name`) });
        el.right.textContent = t('update.stopped_times', { from: clock(u.started_at), to: clock(u.finished_at || u.started_at) });
      }
    }
  }

  let opening = false;
  async function retry() {
    retrying = true;
    try { await fetch('/api/update/retry', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: '{}' }); } catch { /* asked again below */ }
    setTimeout(() => { retrying = false; }, 3000);
  }

  async function ask() {
    try {
      const r = await fetch('/api/update', { headers: { Accept: 'application/json' }, cache: 'no-store' });
      // FinStats itself answers there now: the update is over and the app is up.
      if (r.status === 404) return leave();
      if (r.ok) draw(await r.json());
    } catch { /* between the update's server and FinStats' own: asked again */ }
    if (opening) {
      try {
        const s = await fetch('/api/status', { cache: 'no-store' });
        if (s.ok && !(await s.json()).updating) return leave();
      } catch { /* not up yet */ }
    }
    setTimeout(ask, ASK_EVERY);
  }
  ask();
}

if (typeof document !== 'undefined') main();
