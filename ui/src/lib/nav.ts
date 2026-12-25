// The pages of the FinStats layout, as its menus and its search list them.

import type { IconName } from '@/finui/icons';
import { hasPipeline } from '@/pages/pipeline';
import { t } from './i18n';
import { can, me } from './state';

export interface NavItem {
  href: string;
  label: string;
  icon: IconName;
  group: string;
  /** It has a place in a bar, and is pinned until somebody pins for themselves. */
  primary?: boolean;
  /** Other addresses that are this page's too. */
  also?: string;
  /** An address under its own that is another item's: one's own profile is not Users. */
  not?: string;
}

/** Every page the signed-in person may open, in the menu's order. */
export function navItems(): NavItem[] {
  const profile = `/users/${me().id}`;
  const you = t('nav.groups.you'), watching = t('nav.groups.watching'), library = t('nav.groups.library'), server = t('nav.groups.server');
  const items: (NavItem | false)[] = [
    { href: '/', label: t('nav.dashboard'), icon: 'home', group: you, primary: true },
    { href: '/recap', label: t('nav.recap'), icon: 'recap', group: you },
    { href: profile, label: t('nav.my_profile'), icon: 'user', group: you, primary: true },
    { href: '/for-you', label: t('nav.for_you'), icon: 'compass', group: you },
    { href: '/activity', label: t('nav.activity'), icon: 'activity', group: watching, primary: true },
    { href: '/together', label: t('nav.together'), icon: 'together', group: watching },
    can('see_everyone') && { href: '/users', label: t('nav.users'), icon: 'users', group: library, not: profile },
    { href: '/libraries', label: t('nav.libraries'), icon: 'library', group: library, also: '/items', primary: true },
    { href: '/people', label: t('nav.people'), icon: 'sparkle', group: library },
    { href: '/playback', label: t('nav.playback'), icon: 'sliders', group: watching },
    hasPipeline() && { href: '/pipeline', label: t('nav.pipeline'), icon: 'layers', group: library },
    can('see_server') && { href: '/server', label: t('nav.server'), icon: 'server', group: server },
    can('see_network') && can('see_everyone') && { href: '/security', label: t('nav.security'), icon: 'shield', group: server },
    { href: '/settings', label: t('nav.settings'), icon: 'settings', group: server },
    { href: '/changelog', label: t('nav.patch_notes'), icon: 'tag', group: server },
  ];
  return items.filter((item) => !!item);
}

const isUnder = (path: string, href: string) => path === href || path.startsWith(href + '/');

/** The item whose page `path` is, or is a part of. */
export function itemAt(items: NavItem[], path: string): NavItem | undefined {
  return items.find(({ href, not, also }) => {
    if (not && isUnder(path, not)) return false;
    return href === '/' ? path === '/' : isUnder(path, href) || (!!also && path.startsWith(also));
  });
}
