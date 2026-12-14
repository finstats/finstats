// History-API router with a per-page lifecycle: every page gets an AbortSignal
// and timer helpers that are torn down on the next navigation.

import { state, can, welcomed } from './state.js';
import { t as tr } from './i18n.js';

// The demo lives under a path of its own (see demo.js): the router works in the app's paths.
const { app } = window.finstatsDemo;

const routes = [];
let current = null; // {cleanup: [], abort}
let layoutFn = null;
const listeners = new Set();

export function route(pattern, page, opts = {}) {
  const keys = [];
  if (pattern === '*') { routes.push({ pattern, re: /^\b$/, keys, page, ...opts }); return; } // fallback: never matched directly
  const re = new RegExp('^' + pattern.replace(/:[a-z_]+/gi, (m) => { keys.push(m.slice(1)); return '([^/]+)'; }) + '/?$');
  routes.push({ pattern, re, keys, page, ...opts });
}

export function setLayout(fn) { layoutFn = fn; }
export function onRouteChange(fn) { listeners.add(fn); }

// A parameter is one segment of an address, and pages put it into an API path: decoded to a separator, a `.` or `..`, or
// the start of a query or a fragment, it would reach another endpoint than the page's own ("/items/..%2Fbackups").
const PATHLIKE = /[/\\?#]|^\.\.?$/;

function match(pathname) {
  for (const r of routes) {
    const m = r.re.exec(pathname);
    if (m) {
      const params = {};
      // A broken %-escape ("/items/%ZZ") is an address nothing lives at, not a reason to stop drawing pages.
      try { r.keys.forEach((k, i) => { params[k] = decodeURIComponent(m[i + 1]); }); } catch { continue; }
      if (Object.values(params).some((v) => PATHLIKE.test(v))) continue;
      return { route: r, params };
    }
  }
  return null;
}

/** The route behind an in-app address, if the signed-in user may open it. `key` identifies the address. */
export function resolve(href) {
  let url;
  try { url = new URL(href, location.origin); } catch { return null; }
  if (url.origin !== location.origin) return null;
  const m = match(app(url.pathname));
  if (!m || !state.user || (m.route.perm && !can(m.route.perm))) return null;
  return { ...m, query: url.searchParams, key: app(url.pathname) + url.search };
}

/** Where should this path actually go, given setup/auth state? */
function guard(url) {
  const path = app(url.pathname);
  if (state.status && !state.status.configured) return path === '/setup' ? null : '/setup';
  if (path === '/setup') return '/';
  if (!state.user) {
    if (path === '/login') return null;
    const next = path + url.search;
    return '/login' + (next && next !== '/' ? '?next=' + encodeURIComponent(next) : '');
  }
  if (path === '/login') return '/';
  // Somebody signed in who has never been welcomed, on any browser, is asked its few questions first, then sent on.
  if (!welcomed() && path !== '/welcome') {
    const next = path + url.search;
    return '/welcome' + (next && next !== '/' ? '?next=' + encodeURIComponent(next) : '');
  }
  return null;
}

function teardown() {
  if (!current) return;
  current.abort.abort();
  for (const fn of current.cleanup.splice(0)) { try { fn(); } catch (e) { console.error(e); } }
  current = null;
}

// How many of FinStats' own pages lie behind this history entry. The entry a tab opened on is 0: going
// back from there leaves the app, which is not what Esc is for.
const depth = () => (history.state && history.state.depth) || 0;
/** Is the history entry behind this one a page of FinStats? */
export const canGoBack = () => depth() > 0;

/** `next` as one of FinStats' own pages, else `fallback`. Read the way the browser will read it, never by its first
 *  characters, and with the path's leading slashes made one: normalising `/.//host` or `/a/..//host` leaves a path of
 *  `//host`, which the browser then takes for another site. */
export function ownPage(next, fallback = '/') {
  let to;
  try { to = new URL(next || fallback, location.origin); } catch { return fallback; }
  return to.origin === location.origin ? '/' + to.pathname.replace(/^\/+/, '') + to.search + to.hash : fallback;
}

export function navigate(to, { replace = false, scroll = true } = {}) {
  const url = new URL(to, location.origin);
  if (url.origin !== location.origin) return;
  const own = new URL(ownPage(url.href), location.origin);
  const target = app(own.pathname) + own.search + own.hash;
  if (replace) history.replaceState({ depth: depth() }, '', target);
  else if (target !== app(location.pathname) + location.search + location.hash) history.pushState({ depth: depth() + 1 }, '', target);
  render(scroll);
}

/** Update the query string without re-mounting the page. */
export function replaceQuery(params) {
  const p = new URLSearchParams();
  for (const [k, v] of Object.entries(params)) if (v != null && v !== '') p.set(k, v);
  const str = p.toString();
  history.replaceState({ depth: depth() }, '', location.pathname + (str ? '?' + str : '') + location.hash);
}

function render(scroll = true) {
  const url = new URL(location.href);
  const redirect = guard(url);
  if (redirect) { history.replaceState({ depth: depth() }, '', redirect); return render(scroll); }

  const path = app(url.pathname);
  let m = match(path);
  if (m && m.route.perm && !can(m.route.perm)) {
    history.replaceState({ depth: depth() }, '', '/');
    return render(scroll);
  }
  if (!m) m = { route: routes.find((r) => r.pattern === '*'), params: {} };

  teardown();
  const abort = new AbortController();
  const cleanup = [];
  current = { abort, cleanup };

  const root = layoutFn(m.route.bare ? 'bare' : 'app');
  root.replaceChildren();

  const ctx = {
    params: m.params,
    query: url.searchParams,
    path,
    signal: abort.signal,
    root,
    onCleanup: (fn) => cleanup.push(fn),
    /** Poll while mounted. visibleOnly pauses while the tab is hidden. Returns a function to change the interval. */
    every(fn, ms, { visibleOnly = false } = {}) {
      let timer = null;
      let interval = ms;
      let running = false;
      const tick = async () => {
        if (abort.signal.aborted) return;
        running = true;
        if (!(visibleOnly && document.hidden)) { try { await fn(); } catch (e) { if (e.name !== 'AbortError') console.warn(e); } }
        running = false;
        if (!abort.signal.aborted) timer = setTimeout(tick, interval);
      };
      timer = setTimeout(tick, interval);
      cleanup.push(() => clearTimeout(timer));
      return (next) => {
        if (next === interval) return;
        interval = next;
        if (!running && !abort.signal.aborted) { clearTimeout(timer); timer = setTimeout(tick, interval); }
      };
    },
    title(t) { document.title = t ? tr('router.page_title', { page: t }) : 'FinStats'; },
  };

  if (scroll) window.scrollTo(0, 0);
  for (const fn of listeners) fn(path);
  try {
    m.route.page(ctx);
  } catch (e) {
    console.error(e);
    root.textContent = tr('common.page_failed');
  }
  if (location.hash) {
    requestAnimationFrame(() => document.getElementById(location.hash.slice(1))?.scrollIntoView());
  }
}

export function start() {
  window.addEventListener('popstate', () => render(false));
  document.addEventListener('click', (e) => {
    if (e.defaultPrevented || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
    const a = e.target.closest && e.target.closest('a[href]');
    if (!a || a.target || a.hasAttribute('download')) return;
    const href = app(a.getAttribute('href') || '');
    if (!href || !href.startsWith('/') || href.startsWith('/api/') || href.startsWith('/data/') || href.startsWith('/assets/')) return;
    e.preventDefault();
    navigate(href);
  });
  render(false);
}
