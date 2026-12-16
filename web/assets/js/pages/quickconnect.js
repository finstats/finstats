// Signing in with a code instead of a password (Jellyfin's Quick Connect): the code, how to use it, and a question every
// two seconds about whether somebody has approved it. Jellyfin's own secret never comes here; `id` is FinStats'.

import { h, mount } from '../dom.js';
import { api, isAbort } from '../api.js';
import { button } from '../../finui/components/button/button.js';
import { copyButton, setBusy, spinner } from '../components.js';
import { t } from '../i18n.js';

const ASK_MS = 2000;

/** Whether Jellyfin offers it. Not knowing is no. */
export const quickConnectOffered = (signal) => api.get('/auth/quick-connect', null, { signal, quiet401: true }).then((r) => r.enabled === true, () => false);

/** A new code. The server holds one for each browser: asking again ends the one before. */
export const newCode = (signal) => api.post('/auth/quick-connect', undefined, { signal, quiet401: true });

/**
 * The code `first` and what becomes of it. `signedIn(answer)` once somebody approved it, with what a password's sign-in
 * answers; `back()` when the person would rather type one. Answers the element and how to put the focus in it.
 */
export function quickConnect({ first, signal, signedIn, back }) {
  let attempt = null; // null: over, or about to be replaced
  let timer = null;
  let asking = false;

  const shown = h('div');
  // There before anything is said in it, or a screen reader misses the first thing that is.
  const said = h('p', { class: 'quick-said', role: 'status' });
  const again = button({ variant: 'primary', block: true, hidden: true, onClick: replace }, t('auth.login.quick.new_code'));
  const el = h('div', { class: 'quick' },
    h('p', { id: 'quick-how' }, t('auth.login.quick.how')), shown, said, again,
    button({ variant: 'ghost', block: true, onClick: leave }, t('auth.login.quick.password')));

  const say = (text, waiting) => {
    if (said.dataset.said === text) return; // said once, not every two seconds
    said.dataset.said = text;
    mount(said, [waiting ? spinner() : null, h('span', null, text)]);
  };
  const waiting = () => say(t('auth.login.quick.waiting'), true);

  function show(next) {
    attempt = next;
    const half = Math.ceil(next.code.length / 2);
    mount(shown, h('div', { class: 'quick-box' },
      // Read out a character at a time, not as a hundred thousand and something.
      h('div', { class: 'quick-code', role: 'img', tabIndex: -1, 'aria-label': `${t('auth.login.quick.code')}: ${[...next.code].join(' ')}`, 'aria-describedby': 'quick-how' },
        h('span', null, next.code.slice(0, half)), h('span', null, next.code.slice(half))),
      copyButton(next.code, t('auth.login.quick.copy'))));
    again.hidden = true;
    waiting();
    later();
  }

  function over(text, { renew = true } = {}) {
    attempt = null;
    clearTimeout(timer);
    shown.firstChild?.classList.add('is-over');
    say(text, false);
    again.hidden = !renew;
    if (renew) again.focus();
  }

  function later() {
    clearTimeout(timer);
    if (attempt && !signal.aborted) timer = setTimeout(ask, ASK_MS);
  }

  async function ask() {
    if (asking || !attempt) return;
    const about = attempt;
    asking = true;
    clearTimeout(timer);
    try {
      const answer = await api.post(`/auth/quick-connect/${encodeURIComponent(about.id)}`, undefined, { signal, quiet401: true });
      // Signed in, even if the page was just turned back to the password: the browser holds the session now.
      if (answer.user) { attempt = null; signedIn(answer); return; }
      if (about === attempt) waiting();
    } catch (e) {
      if (isAbort(e) || about !== attempt) return;
      // Jellyfin or FinStats out of reach for a moment: the code is still good, so the question is asked again.
      if (e.status === 0 || e.status >= 500) say(t('auth.login.quick.unreachable'), true);
      else over(e.status === 404 ? t('auth.login.quick.expired') : e.message, { renew: e.status !== 409 });
    } finally { asking = false; later(); }
  }

  async function replace() {
    setBusy(again, true, t('auth.login.quick.starting'));
    try {
      const next = await newCode(signal);
      setBusy(again, false);
      show(next);
      focus();
    } catch (e) {
      if (isAbort(e)) return;
      setBusy(again, false);
      over(e.message, { renew: e.status !== 409 });
    }
  }

  function leave() {
    const id = attempt && attempt.id;
    attempt = null;
    clearTimeout(timer);
    // Not waited for: a code nobody gives up ends by itself.
    if (id) api.del(`/auth/quick-connect/${encodeURIComponent(id)}`, { quiet401: true }).catch(() => {});
    back();
  }

  const focus = () => shown.querySelector('.quick-code').focus();
  // On a phone the code is approved in another app, and a page behind one is not run: it asks as soon as it is back.
  document.addEventListener('visibilitychange', () => { if (!document.hidden) ask(); }, { signal });
  signal.addEventListener('abort', () => clearTimeout(timer), { once: true });

  show(first);
  return { el, focus };
}
