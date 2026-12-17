// The History-API router. An address leads to a page component, drawn afresh at every navigation: what a page started
// (a request, a timer, a listener) ends when it is unmounted.

import { Component, type ComponentType, type ReactNode, useSyncExternalStore } from 'react';
import { flushSync } from 'react-dom';
import { t } from './i18n';
import { withServer, idPath, idList, ID_QUERIES } from './ids';
import { state, can, welcomed, type Permission } from './state';

type Params = Record<string, string>;
export interface PageProps { params: Params; query: URLSearchParams }
export type Page = ComponentType<PageProps>;
/** What a page will ask for, so that it can be asked for before the page is opened: the page's own loaders. */
export type Prefetch = (at: PageProps & { signal: AbortSignal }) => (() => Promise<unknown>)[];

interface RouteOptions {
  /** Outside the app's menus: signing in, the setup. */
  bare?: boolean;
  /** Whoever lacks it is sent home. */
  perm?: Permission;
  prefetch?: Prefetch;
}
interface Route extends RouteOptions { pattern: string; re: RegExp; keys: string[]; page: Page }
interface Match { route: Route; params: Params; canonical?: string }
/** The page on screen. `visit` is another number at every navigation. */
interface Place extends PageProps { route: Route; path: string; visit: number }

const routes: Route[] = [];
const listeners = new Set<(path: string) => void>();

export function route(pattern: string, page: Page, options: RouteOptions = {}): void {
  const keys: string[] = [];
  // The fallback is never matched, only asked for.
  const source = pattern === '*' ? '^\\b$' : '^' + pattern.replace(/:[a-z_]+/gi, (m) => { keys.push(m.slice(1)); return '([^/]+)'; }) + '/?$';
  routes.push({ pattern, re: new RegExp(source), keys, page, ...options });
}

/** `fn` is told the path of every page opened. Answers how to stop. */
export function onRouteChange(fn: (path: string) => void): () => void {
  listeners.add(fn);
  return () => { listeners.delete(fn); };
}

// A parameter is one segment of an address, and pages put it into an API path: decoded to a separator, a `.` or `..`, or
// the start of a query or a fragment, it would reach another endpoint than the page's own ("/items/..%2Fbackups").
const PATHLIKE = /[/\\?#]|^\.\.?$/;

function match(pathname: string): Match | null {
  for (const r of routes) {
    const m = r.re.exec(pathname);
    if (!m) continue;
    const params: Params = {};
    // A broken %-escape ("/items/%ZZ") is an address nothing lives at, not a reason to stop drawing pages.
    try { r.keys.forEach((k, i) => { params[k] = decodeURIComponent(m[i + 1]!); }); } catch { continue; }
    if (Object.values(params).some((v) => PATHLIKE.test(v))) continue;
    // `:id` is always a person, a title, a library or somebody credited: an id of a server (`ids.ts`). One from an
    // address saved before ids carried their server is read as the first server's, and `canonical` is the address
    // the page has now, so everything that compares addresses sees one spelling.
    if (params.id === undefined) return { route: r, params };
    params.id = withServer(params.id);
    const canonical = r.pattern.replace(/:[a-z_]+/gi, (k) => (k === ':id' ? idPath(params.id!) : encodeURIComponent(params[k.slice(1)]!)));
    return { route: r, params, canonical };
  }
  return null;
}

/** The ids in an address's query, each as FinStats keeps it (`ID_QUERIES`): an old link filters as it did. */
function ownQuery(query: URLSearchParams): URLSearchParams {
  for (const name of ID_QUERIES) if (query.has(name)) query.set(name, idList(query.get(name)));
  return query;
}

/** The route behind an in-app address, if the signed-in user may open it. `key` identifies the address. */
export function resolve(href: string): (Match & { query: URLSearchParams; key: string }) | null {
  let url: URL;
  try { url = new URL(href, location.origin); } catch { return null; }
  if (url.origin !== location.origin) return null;
  const m = match(url.pathname);
  if (!m || !state.user || (m.route.perm && !can(m.route.perm))) return null;
  return { ...m, query: ownQuery(url.searchParams), key: url.pathname + url.search };
}

/** Where this address really goes, given whether FinStats is set up and who is signed in; null to stay. */
function guard(url: URL): string | null {
  const path = url.pathname, wanted = path + url.search;
  const then = (page: string) => page + (wanted && wanted !== '/' ? '?next=' + encodeURIComponent(wanted) : '');
  if (state.status && !state.status.configured) return path === '/setup' ? null : '/setup';
  if (path === '/setup') return '/';
  if (!state.user) return path === '/login' ? null : then('/login');
  if (path === '/login') return '/';
  // Somebody signed in who has never been welcomed, on any browser, is asked its few questions first, then sent on.
  return !welcomed() && path !== '/welcome' ? then('/welcome') : null;
}

// ---------------------------------------------------------------- history entries

// How many of FinStats' own pages lie behind this history entry. The entry a tab opened on is 0: going
// back from there leaves the app, which is not what Esc is for.
const depth = (): number => history.state?.depth || 0;
/** Is the history entry behind this one a page of FinStats? */
export const canGoBack = () => depth() > 0;
/** The page that entry holds, kept with this one: what was on screen last may as well be the page ahead (after Back). */
export const pageBehind = (): string | null => (canGoBack() && history.state.from) || null;
// This entry's state, kept when its address changes, and the state of one pushed from here.
const sameEntry = () => ({ depth: depth(), from: pageBehind() });
export const nextEntry = () => ({ depth: depth() + 1, from: location.pathname });

/** `next` as one of FinStats' own pages, else `fallback`. Read the way the browser will read it, never by its first
 *  characters, and with the path's leading slashes made one: normalising `/.//host` or `/a/..//host` leaves a path of
 *  `//host`, which the browser then takes for another site. */
export function ownPage(next: string | null | undefined, fallback = '/'): string {
  let to: URL;
  try { to = new URL(next || fallback, location.origin); } catch { return fallback; }
  return to.origin === location.origin ? '/' + to.pathname.replace(/^\/+/, '') + to.search + to.hash : fallback;
}

// Something that lies over the page and is left by Back: the story. It has a history entry of its own, at the page's own
// address, so Back takes that away and the page under it stays as it was.
let layer: { onBack: () => void } | null = null;
let dropping = false;   // the layer closed by itself, and the step back over its entry is on its way

/** Put a layer over the page. `onBack` closes it when Back is pressed. Answers what to call when it closes any other way. */
export function openLayer(onBack: () => void): () => void {
  history.pushState(nextEntry(), '', location.href);
  const mine = layer = { onBack };
  return () => { if (layer !== mine) return; layer = null; dropping = true; history.back(); };
}

function stepped(): void {
  if (dropping) { dropping = false; return; }
  if (layer) { const { onBack } = layer; layer = null; onBack(); return; }
  open(false);
}

// ---------------------------------------------------------------- going somewhere

export function navigate(to: string, { replace = false, scroll = true } = {}): void {
  const url = new URL(to, location.origin);
  if (url.origin !== location.origin) return;
  const target = ownPage(url.href);
  // From a layer, the new page takes the layer's entry: Back from it is the page the layer lay over, once.
  if (layer) { layer = null; replace = true; }
  if (replace) history.replaceState(sameEntry(), '', target);
  else if (target !== location.pathname + location.search + location.hash) history.pushState(nextEntry(), '', target);
  open(scroll);
}

/** Change the query string while the page stays as it is. */
export function replaceQuery(params: Record<string, string | number | null | undefined>): void {
  const p = new URLSearchParams();
  for (const [k, v] of Object.entries(params)) if (v != null && v !== '') p.set(k, String(v));
  const query = p.toString();
  history.replaceState(sameEntry(), '', location.pathname + (query ? '?' + query : '') + location.hash);
}

let place: Place | null = null;
const watching = new Set<() => void>();
const watch = (fn: () => void) => { watching.add(fn); return () => { watching.delete(fn); }; };
/** The page on screen; null before the first. */
export const usePlace = (): Place | null => useSyncExternalStore(watch, () => place);

/** Opens the page of the address the browser shows. */
function open(scroll = true, rewritten = false): void {
  const url = new URL(location.href);
  const instead = guard(url);
  if (instead) { history.replaceState(sameEntry(), '', instead); return open(scroll); }
  const found = match(url.pathname);
  if (found?.route.perm && !can(found.route.perm)) { history.replaceState(sameEntry(), '', '/'); return open(scroll); }

  // An address from before ids carried their server becomes the one the page has now, in place: the id it is the page
  // of, and the ids it filters by (`?user_id=`). A query nothing is wrong with is left in the spelling it came in.
  const path = found?.canonical && found.canonical !== url.pathname.replace(/\/$/, '') ? found.canonical : null;
  const old = ID_QUERIES.some((name) => url.searchParams.has(name) && idList(url.searchParams.get(name)) !== url.searchParams.get(name));
  // Once: an address that still differs after it was rewritten is left as it is, never rewritten for ever.
  if ((path || old) && !rewritten) {
    const query = old ? '?' + ownQuery(new URLSearchParams(url.search)) : url.search;
    history.replaceState(sameEntry(), '', (path || url.pathname) + query + url.hash);
    return open(scroll, true);
  }

  if (scroll) window.scrollTo(0, 0);
  const { route: to, params } = found ?? { route: routes.find((r) => r.pattern === '*')!, params: {} };
  // Drawn before this returns: after Back, the browser puts the scroll where it was on a page that is as tall again.
  flushSync(() => {
    place = { route: to, params, query: ownQuery(url.searchParams), path: url.pathname, visit: (place?.visit ?? 0) + 1 };
    for (const fn of listeners) fn(url.pathname);
    for (const fn of [...watching]) fn();
  });
  if (location.hash) requestAnimationFrame(() => document.getElementById(location.hash.slice(1))?.scrollIntoView());
}

/** Opens the first page, and takes over the links: a click on one of FinStats' own is a navigation, not a load. */
export function start(): void {
  window.addEventListener('popstate', stepped);
  document.addEventListener('click', (e) => {
    if (e.defaultPrevented || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
    const a = e.target instanceof Element ? e.target.closest<HTMLAnchorElement>('a[href]') : null;
    if (!a || a.target || a.hasAttribute('download')) return;
    const href = a.getAttribute('href');
    if (!href || !href.startsWith('/') || href.startsWith('/api/')) return;
    e.preventDefault();
    navigate(href);
  });
  open(false);
}

// ---------------------------------------------------------------- drawing it

/** A page that fails to draw says so in its place; the menus around it still work. */
class PageBoundary extends Component<{ children: ReactNode }, { failed: boolean }> {
  override state = { failed: false };
  static getDerivedStateFromError() { return { failed: true }; }
  override componentDidCatch(error: unknown) { console.error(error); }
  override render() { return this.state.failed ? t('common.page_failed') : this.props.children; }
}

export type LayoutProps = { path: string; children: ReactNode };

/** The page on screen: inside `Layout`, or alone in the middle of the window (`bare`). */
export function Router({ Layout }: { Layout: ComponentType<LayoutProps> }) {
  const at = usePlace();
  if (!at) return null;
  const page = (
    <PageBoundary key={at.visit}>
      <at.route.page params={at.params} query={at.query} />
    </PageBoundary>
  );
  if (at.route.bare) return <main className="bare">{page}</main>;
  // A menu drawn for somebody else, or for other permissions, is another menu.
  const { id, is_admin, permissions, features } = state.user!;
  return <Layout key={JSON.stringify([id, is_admin, permissions, features])} path={at.path}>{page}</Layout>;
}
