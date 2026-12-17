// FinStats' context menus (FinUI's context-menu): wherever a title, a person or a library is a link (a poster on the
// dashboard, a row of a list, a name in a table), a right-click, a long-press or the menu key offers what can be done
// to it. One for the whole app, reading the link itself: a page draws nothing for it, and a new page's links have a menu
// the day they are written. The link's `data-type` (a Jellyfin type; `typed()` in components/media) is what says a title
// is a film or a show, the two things a watchlist holds; a link without one is offered everything else.

import { useEffect } from 'react';
import { closeMenu, ContextMenu, type MenuAction, type MenuRequest } from '@/components/ui/context-menu';
import { watchable, watchMenuItem } from '@/components/watchlist';
import type { IconName } from '@/finui/icons';
import { t } from '@/lib/i18n';
import { bareId, idPath, withServer } from '@/lib/ids';
import { navigate, onRouteChange } from '@/lib/router';
import { state } from '@/lib/state';

type Items = MenuRequest['items'];
type Section = 'items' | 'users' | 'people' | 'libraries';
interface Target { section: Section; id: string; path: string }

const ICONS: Record<Section, IconName> = { items: 'film', users: 'user', people: 'user', libraries: 'library' };

/** What a link leads to, or null when it is not one of FinStats' own things. */
export function linkTarget(link: Element): Target | null {
  const href = link.getAttribute('href');
  if (!href?.startsWith('/') || href.startsWith('//')) return null;
  const path = href.split(/[?#]/)[0]!;
  const m = /^\/(items|libraries|people)\/([^/]+)\/?$/.exec(path) ?? /^\/(users)\/([^/]+)(?:\/[a-z]+)?\/?$/.exec(path);
  return m && { section: m[1] as Section, id: withServer(decodeURIComponent(m[2]!)), path };
}

function nameOf(link: Element): string {
  const name = link.getAttribute('aria-label') || (link.querySelector('[class*="name"], [class*="title"]') ?? link).textContent;
  return String(name || '').replace(/\s+/g, ' ').trim().slice(0, 80);
}

async function copyText(text: string): Promise<void> {
  try { await navigator.clipboard.writeText(text); return; } catch { /* not a secure origin: the old way */ }
  const field = document.createElement('textarea');
  field.value = text;
  field.readOnly = true;
  field.className = 'sr-only';
  document.body.append(field);
  field.select();
  try { document.execCommand('copy'); } finally { field.remove(); }
}

function itemsFor(link: HTMLElement, { section, id, path }: Target): Items {
  // A person's timeline and watchlist are theirs: the menu is the person's.
  const here = section === 'users' ? `/users/${idPath(id)}` : path;
  const isMine = section === 'users' && state.user?.id === id;
  return [
    { label: t('menus.open'), icon: ICONS[section], onSelect: () => navigate(here) },
    section === 'users' && { label: t('menus.timeline'), icon: 'activity', onSelect: () => navigate(`${here}/timeline`) },
    isMine && { label: t('terms.watchlist'), icon: 'bookmark', onSelect: () => navigate(`${here}/watchlist`) },
    { label: t('menus.new_tab'), icon: 'external', href: here, newTab: true },
    { separator: true },
    ...(section === 'items' ? itemsForTitle(id, link.dataset.type) : []),
    { separator: true },
    { label: t('menus.copy_link'), icon: 'link', onSelect: () => { void copyText(new URL(here, location.origin).href); } },
  ];
}

function itemsForTitle(id: string, type?: string): Items {
  const jellyfin = state.user?.jellyfin_details;
  return [
    watchable(type) && watchMenuItem({ item_id: id }),
    jellyfin ? { label: t('common.open_in_jellyfin'), icon: 'play', href: jellyfin + encodeURIComponent(bareId(id)), newTab: true } : null,
  ];
}

const elsewhere = (label: string, href: string): MenuAction => ({ label, icon: 'external', href, newTab: true });

/** What can be done with a title the library does not have yet (Coming up). There is no link to read, so its card names
 *  the title itself (`notHere()` in components/media). */
function itemsNotHere({ kind, name, tmdb, tvdb, year }: DOMStringMap): Items {
  const isFilm = kind === 'Movie';
  const title = { kind, tmdb_id: tmdb || null, tvdb_id: tvdb || null, title: name, year: year ? Number(year) : null };
  return [
    state.user?.features?.upcoming && { label: t('menus.in_pipeline'), icon: 'calendar', onSelect: () => navigate('/pipeline?tab=upcoming') },
    { separator: true },
    watchMenuItem(title),
    // Its page on TMDB and TVDB, in the forms a title's own page links them (`stats.rs`).
    tmdb ? elsewhere(t('menus.open_tmdb'), `https://www.themoviedb.org/${isFilm ? 'movie' : 'tv'}/${encodeURIComponent(tmdb)}`) : null,
    tvdb && !isFilm ? elsewhere(t('menus.open_tvdb'), `https://www.thetvdb.com/dereferrer/series/${encodeURIComponent(tvdb)}`) : null,
    { separator: true },
    { label: t('menus.copy_title'), icon: 'copy', onSelect: () => { void copyText(isFilm && year ? `${name} (${year})` : name!); } },
  ];
}

/** What the element pressed offers; null leaves it to the browser's own menu. */
function resolve(el: Element): Omit<MenuRequest, 'at'> | null {
  if (!state.user || el.closest('input, textarea, select, [contenteditable], .fui-context-menu')) return null;

  const link = el.closest<HTMLElement>('a[href]');
  const target = link && linkTarget(link);
  if (target) {
    const name = nameOf(link);
    return { items: itemsFor(link, target), from: link, label: name ? t('menus.actions_for', { name }) : t('menus.actions') };
  }

  const card = !link && el.closest<HTMLElement>('[data-not-here]');
  if (!card || !card.dataset.name) return null;
  return { items: itemsNotHere(card.dataset), from: card, label: t('menus.actions_for', { name: card.dataset.name }) };
}

/** Once, for the whole app. */
export function ContextMenus() {
  useEffect(() => onRouteChange(() => closeMenu({ instant: true })), []);
  return <ContextMenu resolve={resolve} />;
}
