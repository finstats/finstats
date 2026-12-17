// Simple mode's shell: FinUI's top bar, solid, across the top of every page. FinStats' name and mark on the left; on the
// right the search, the sections (Home as an icon) and a gear for settings, the patch notes, the theme and signing out.
// Below 820 px the sections fold into one menu button. Esc steps back out of a detail page, as in the FinStats layout.

import { DropdownMenu } from '@/components/ui/dropdown-menu';
import { Icon } from '@/components/ui/icon';
import { TopBar, type TopBarLink } from '@/components/ui/top-bar';
import { Logo } from '@/components/logo';
import { api } from '@/lib/api';
import { type Up, useEscBack } from '@/lib/esc';
import { t } from '@/lib/i18n';
import { type LayoutProps, navigate } from '@/lib/router';
import { can, me, resetCaches, setTheme, state, type Theme, theme } from '@/lib/state';
import { Search } from './search';

export function SimpleShell({ path, children }: LayoutProps) {
  useEscBack(upFrom);
  return (
    <div className="simple-app">
      <TopBar
        variant="solid"
        label="FinStats"
        brand={{ href: '/', mark: <Logo size={26} />, name: <span>FinStats</span> }}
        lead={<Search />}
        links={sections()}
        actions={<><SectionsMenu /><Gear /></>}
        current={sectionOf(path)}
      />
      <main className="simple-main" id="main">{children}</main>
    </div>
  );
}

// ---------------------------------------------------------------- the sections

/** The sections the bar names, for this person: Users only for whoever may see everyone. */
function sections(): TopBarLink[] {
  return [
    { key: 'home', href: '/', label: <Icon name="home" size={16} />, name: t('simple.nav.home') },
    { key: 'libraries', href: '/libraries', label: t('simple.nav.libraries') },
    ...(can('see_everyone') ? [{ key: 'users', href: '/users', label: t('simple.nav.users') }] : []),
    { key: 'history', href: '/history', label: t('simple.nav.history') },
    { key: 'graphs', href: '/graphs', label: t('simple.nav.graphs') },
  ];
}

/** Which section a page belongs to: a title is part of Libraries. */
function sectionOf(path: string): string | null {
  const top = path.split('/')[1]!;
  if (top === '') return 'home';
  if (top === 'items') return 'libraries';
  return top;
}

/** The sections on a phone, where the bar has no room for them. */
function SectionsMenu() {
  return (
    <DropdownMenu
      className="simple-menu-button"
      label={t('simple.sections')}
      icon="menu"
      iconOnly
      items={() => sections().map(({ key, href, label, name }) => ({
        label: name ?? String(label),
        href,
        icon: key === 'home' ? 'home' : null,
      }))}
    />
  );
}

// ---------------------------------------------------------------- the gear

const THEMES: { value: Theme; label: string; icon: 'monitor' | 'sun' | 'moon' }[] = [
  { value: 'device', label: t('theme.is_device'), icon: 'monitor' },
  { value: 'light', label: t('theme.is_light'), icon: 'sun' },
  { value: 'dark', label: t('theme.is_dark'), icon: 'moon' },
];

function Gear() {
  return (
    <DropdownMenu
      className="simple-gear"
      label={t('simple.menu')}
      icon="settings"
      iconOnly
      items={() => [
        { label: t('nav.my_profile'), icon: 'user', href: `/users/${me().id}` },
        { label: t('nav.settings'), icon: 'settings', href: '/settings' },
        { label: t('nav.patch_notes'), icon: 'tag', href: '/changelog' },
        { separator: true },
        ...THEMES.map(({ value, label, icon }) => ({
          label,
          icon,
          hint: theme.get() === value ? '✓' : undefined,
          onSelect: () => setTheme(value),
        })),
        { separator: true },
        { label: t('auth.sign_out'), icon: 'logout', onSelect: signOut },
      ]}
    />
  );
}

async function signOut() {
  try { await api.post('/auth/logout', {}, { quiet401: true }); } catch { /* signing out anyway */ }
  state.user = null;
  resetCaches();
  navigate('/login');
}

// ---------------------------------------------------------------- Esc

/** Where Esc leads: the FinStats layout's rule, for the pages this one has. */
function upFrom(path: string): Up | null {
  if (/^\/libraries\/[^/]+/.test(path)) return { up: '/libraries' };
  if (/^\/users\/[^/]+/.test(path)) return can('see_everyone') ? { up: '/users' } : null;
  if (/^\/items\/[^/]+/.test(path)) return { up: '/libraries', back: true };
  if (/^\/settings\/tasks\/[^/]+/.test(path)) return { up: '/settings/tasks' };
  // A key being made or changed: a step back, with what was filled in.
  if (/^\/settings\/keys\/[^/]+/.test(path)) return { up: '/settings/keys', back: true };
  return null;
}
