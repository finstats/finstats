// App-wide state: the server's status, who is signed in, and what this browser chose.

import { api, clearViewCache } from './api';
import { lang } from './i18n';
import { withServer } from './ids';
import { shared, store, useShared } from './store';

/** As `auth::Perms` on the server has them. */
export type Permission = 'see_everyone' | 'see_network' | 'see_downloads' | 'see_server' | 'notify' | 'manage';

/** Who is signed in, as `/api/auth/me` says it. */
export interface Me {
  id: string;
  name: string;
  is_admin: boolean;
  has_image?: boolean;
  welcomed?: boolean;
  permissions?: Partial<Record<Permission, boolean>>;
  features?: Record<string, any>;
  /** How many streams they are shown right now, as signing in said it. */
  now_playing?: number;
  /** The day the history they may see begins on, as `YYYY-MM-DD`. */
  first_day?: string | null;
  /** The address of a title's page in Jellyfin, to which its id is added. */
  jellyfin_details?: string | null;
  /** Where FinStats is reached from outside, if it has been told. */
  public_url?: string | null;
}
export interface Status { configured: boolean; version: string; server_name?: string }

export const state: { status: Status | null; user: Me | null } = { status: null, user: null };
/** The signed-in person, for a page only they can open. */
export const me = (): Me => state.user!;

export const isAdmin = () => !!state.user?.is_admin;
/** What the signed-in user may see or do. The server enforces all of it; this only decides what to draw. */
export const can = (perm: Permission) => !!(state.user?.is_admin || state.user?.permissions?.[perm]);

// Small cache so every user combobox doesn't refetch the list.
export interface Person { id: string; name: string; [more: string]: any }
let usersCache: Person[] | null = null;
let usersAt = 0;
export async function userList(signal?: AbortSignal): Promise<Person[]> {
  if (usersCache && Date.now() - usersAt < 60000) return usersCache;
  const data = await api.get('/users', null, { signal });
  const users: Person[] = (data.users || []).slice().sort((a: Person, b: Person) => a.name.localeCompare(b.name, lang()));
  usersCache = users;
  usersAt = Date.now();
  return users;
}
export function resetCaches() { usersCache = null; clearViewCache(); }

// ---- "new version" hint: a dot on the Patch notes tab until the notes have been opened
const SEEN_KEY = 'finstats.seenVersion';
/** The version the server runs, which may change while this tab stays open. */
export const running = shared<string | null>(null);
const seen = shared<string | null>(store.get(SEEN_KEY));
export function markVersionSeen(version: string | null | undefined): void {
  if (!version) return;
  store.set(SEEN_KEY, version);
  seen.set(version);
}
/** The status bar heard which version answers: the server may have been updated under this tab. */
export function noteRunningVersion(version: string | null | undefined): void {
  if (!version || !state.status || state.status.version === version) return;
  state.status.version = version;
  running.set(version);
}
export function useUnseenVersion(): boolean {
  const version = useShared(running);
  return useShared(seen) !== version && !!version;
}

// ---- the mobile menu: one of FinUI mobile-nav's styles, this browser's choice (a phone picks its own menu). Nothing stored
// is the tab bar; a stored key FinUI does not know reads as the tab bar too.
const MOBILE_NAV_KEY = 'finstats.mobileNav';
export const mobileNav = shared(store.get(MOBILE_NAV_KEY) || '');
export function setMobileNav(key: string): void {
  store.set(MOBILE_NAV_KEY, key);
  mobileNav.set(key);
}

// ---- the desktop menu: one of FinUI desktop-nav's styles, the side a sidebar sits on and what Pinned holds, all this
// browser's (like the phone's menu). Nothing stored is today's sidebar on the left, with the primary pages pinned.
const DESKTOP_NAV_KEY = 'finstats.desktopNav', DESKTOP_SIDE_KEY = 'finstats.desktopNavSide', PINS_KEY = 'finstats.desktopNavPins';
export interface DesktopNavChoice { style: string; side: 'left' | 'right'; pins: string[] | null }
function storedPins(): string[] | null {
  try {
    const pins = JSON.parse(store.get(PINS_KEY) || 'null');
    // A pinned page is kept by its address, and one's own profile has an id in it: one pinned before ids carried their
    // server is the same page (`ids.ts`).
    return Array.isArray(pins) ? pins.map((p) => String(p).replace(/^\/users\/([^/]+)$/, (_, id) => '/users/' + withServer(id))) : null;
  } catch { return null; }
}
export const desktopNav = shared<DesktopNavChoice>({
  style: store.get(DESKTOP_NAV_KEY) || '',
  side: store.get(DESKTOP_SIDE_KEY) === 'right' ? 'right' : 'left',
  pins: storedPins(),
});
export function setDesktopNav(change: Partial<DesktopNavChoice>): void {
  if (change.style !== undefined) store.set(DESKTOP_NAV_KEY, change.style);
  if (change.side !== undefined) store.set(DESKTOP_SIDE_KEY, change.side);
  if (change.pins !== undefined) store.set(PINS_KEY, JSON.stringify(change.pins));
  desktopNav.set({ ...desktopNav.get(), ...change });
}

// ---- where search opens: in the menu (it grows out of the menu's own search into the menu) or in the page (in the page's
// place), this browser's choice like the menus. Nothing stored is the menu.
const SEARCH_MODE_KEY = 'finstats.searchMode';
export type SearchMode = 'menu' | 'page';
export const searchMode = (): SearchMode => (store.get(SEARCH_MODE_KEY) === 'page' ? 'page' : 'menu');
export const setSearchMode = (mode: SearchMode) => store.set(SEARCH_MODE_KEY, mode);

// ---- which layout this browser wears: FinStats (the menu and every page), or Simple (a bar across the top and the half
// of FinStats a classic Plex stats server has), this browser's choice like the menus. Nothing stored is FinStats.
// theme.ts reads the same key before the first paint; switching reloads, because each layout loads only its own modules.
const LAYOUT_KEY = 'finstats.layout';
export type Layout = 'finstats' | 'simple';
export const layoutChoice = (): Layout => (store.get(LAYOUT_KEY) === 'simple' ? 'simple' : 'finstats');
export function setLayoutChoice(layout: Layout, to = location.pathname + location.search) {
  if (layout === 'simple') store.set(LAYOUT_KEY, 'simple'); else store.remove(LAYOUT_KEY);
  location.assign(to);
}

// ---- the welcome: shown once to each person, on whichever browser they first sign in, so the server keeps it
// (`user.welcomed`); what it asks stays this browser's choice.
export const welcomed = () => !!state.user?.welcomed;
export async function markWelcomed(): Promise<void> {
  await api.put('/me/welcomed', {});
  if (state.user) state.user.welcomed = true;
}

// ---- theme: 'device' (nothing stored, app.css follows the device), 'light' or 'dark', this browser's
// choice. theme.ts applies the stored one before the first paint; this changes it afterwards.
const THEME_KEY = 'finstats.theme';
export type Theme = 'device' | 'light' | 'dark';
export const THEMES: Theme[] = ['device', 'light', 'dark'];
function storedTheme(): Theme {
  const t = store.get(THEME_KEY);
  return t === 'light' || t === 'dark' ? t : 'device';
}
export const theme = shared<Theme>(storedTheme());
/** Apply a choice, and keep it (Device is the absence of one). */
export function setTheme(t: Theme): void {
  if (t === 'device') store.remove(THEME_KEY); else store.set(THEME_KEY, t);
  theme.set(t);
  applyTheme();
}
export function applyTheme(): void {
  const t = theme.get(), root = document.documentElement;
  atOnce(() => { if (t === 'device') delete root.dataset.theme; else root.dataset.theme = t; });
  // the browser's own bar: each tag carries one scheme's colour; a choice switches the other off
  for (const m of document.querySelectorAll<HTMLMetaElement>('meta[name="theme-color"]')) {
    m.dataset.media ??= m.media;
    const light = m.dataset.media.includes('light');
    m.media = t === 'device' ? m.dataset.media : (t === 'light') === light ? 'all' : 'not all';
  }
}
/** Changes the page's colours at once: every link, button and card that fades its colour on hover would otherwise fade
 *  into the other theme, each at its own pace. The fades the change started are finished at once (asking for them takes
 *  the new colours first); hover fades as before, and the switch itself still moves. */
const COLOUR = /color|background|border|fill|stroke|shadow|outline/;
function atOnce(change: () => void): void {
  change();
  for (const a of document.getAnimations()) {
    if (a instanceof CSSTransition && COLOUR.test(a.transitionProperty) && !(a.effect as KeyframeEffect | null)?.target?.closest('.fui-theme-switch')) a.finish();
  }
}
/** The device turning light or dark changes the page as a choice does: at once. */
export function followDevice(): void {
  matchMedia('(prefers-color-scheme: dark)').addEventListener('change', () => { if (theme.get() === 'device') atOnce(() => {}); });
}
