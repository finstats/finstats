// What stands around every page of the FinStats layout: the desktop and the phone's menu (FinUI's, each in the style this
// browser chose), the search they hold, the status bar, and the button back to the top.

import { type CSSProperties, useEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react';
import { Logo } from '@/components/logo';
import { Avatar } from '@/components/media';
import { NARROW, PageSearch, useSearchHost } from '@/components/search-host';
import { StatusBar } from '@/components/status-bar';
import { Button } from '@/components/ui/button';
import { DesktopNav } from '@/components/ui/desktop-nav';
import { cornerOf as desktopCorner, infoOf, sideOf } from '@/components/ui/desktop-nav.plan';
import { Icon } from '@/components/ui/icon';
import { MobileNav } from '@/components/ui/mobile-nav';
import { cornerOf as mobileCorner, STYLES as MOBILE_STYLES, styleOf as mobileStyleOf } from '@/components/ui/mobile-nav.plan';
import { ThemeSwitch } from '@/components/ui/theme-switch';
import { ToTop } from '@/components/ui/to-top';
import { cn } from '@/finui/cn';
import { type Up, useEscBack } from '@/lib/esc';
import { useListener } from '@/lib/hooks';
import { t } from '@/lib/i18n';
import { itemAt, navItems } from '@/lib/nav';
import { type LayoutProps, onRouteChange } from '@/lib/router';
import { can, desktopNav, me, mobileNav, setDesktopNav, setTheme, theme, useUnseenVersion } from '@/lib/state';
import { useShared } from '@/lib/store';

/** Where Esc leads from this page; null on top-level pages. */
function upFrom(path: string): Up | null {
  const isUnder = (pattern: RegExp) => pattern.test(path);
  // Everything in a library, back to the library.
  if (isUnder(/^\/libraries\/[^/]+\/titles/)) return { up: path.replace(/\/titles\/?$/, '') };
  if (isUnder(/^\/libraries\/[^/]+/)) return { up: '/libraries' };
  if (isUnder(/^\/users\/[^/]+\/(timeline|watchlist)$/)) return { up: path.replace(/\/(timeline|watchlist)$/, '') };
  // Your own profile is a top-level page.
  if (isUnder(/^\/users\/[^/]+/)) return can('see_everyone') && path !== `/users/${me().id}` ? { up: '/users' } : null;
  if (isUnder(/^\/items\/[^/]+/)) return { up: '/libraries', back: true };
  if (isUnder(/^\/people\/[^/]+/)) return { up: '/people', back: true };
  // A job's schedule, back to the list.
  if (isUnder(/^\/settings\/tasks\/[^/]+/)) return { up: '/settings/tasks' };
  // A key being made or changed: a step back, with what was filled in.
  if (isUnder(/^\/settings\/keys\/[^/]+/)) return { up: '/settings/keys', back: true };
  return null;
}

const narrow = matchMedia(NARROW);
function useNarrow(): boolean {
  return useSyncExternalStore((changed) => {
    narrow.addEventListener('change', changed);
    return () => narrow.removeEventListener('change', changed);
  }, () => narrow.matches);
}

/** How tall the status bar is (app.css), in px. */
const statusBarHeight = () => parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--statusbar-h')) || 26;

export function Shell({ path, children }: LayoutProps) {
  const app = useRef<HTMLDivElement>(null);
  const main = useRef<HTMLElement>(null);
  const [menuButton, setMenuButton] = useState<HTMLElement | null>(null);   // where the phone menu's button goes
  const [menuOpen, setMenuOpen] = useState(false);
  const [isPageSearching, setPageSearching] = useState(false);
  const search = useSearchHost();

  const desktop = useShared(desktopNav);
  const style = infoOf(desktop.style), side = sideOf(style.key, desktop.side);
  const mobileStyle = mobileStyleOf(useShared(mobileNav));
  const { space } = MOBILE_STYLES.find((s) => s.key === mobileStyle)!;
  const [bar] = useState(statusBarHeight);

  const items = useMemo(navItems, []);
  const unseen = useUnseenVersion();
  const pages = items.map((item) => ({ ...item, key: item.href, dot: item.href === '/changelog' && unseen }));
  const here = itemAt(items, path)?.href ?? null;

  // Any page opened closes the phone's menu, Back too; and a search that takes the page's place needs it in sight.
  useEffect(() => onRouteChange(() => setMenuOpen(false)), []);
  useEffect(() => { if (search.isInPage) setMenuOpen(false); }, [search.isInPage]);

  useEscBack(upFrom);
  // Ctrl+Space. `code` rather than `key`, so it is the same physical shortcut on every keyboard layout.
  useListener(document, 'keydown', (e) => {
    if (!e.ctrlKey || e.metaKey || e.altKey || e.shiftKey || e.code !== 'Space') return;
    e.preventDefault();
    if (app.current?.closest('[inert]')) return;   // something lies over the whole page (the recap's story)
    search.open();
  });

  // A dock keeps the bottom, so the status bar goes to the top; a phone's menu that keeps the bottom takes its place.
  const isDock = style.edge === 'bottom';
  const kept = useNarrow()
    ? [mobileCorner(mobileStyle), space ? null : { bottom: bar }]
    : [desktopCorner(style.key, side), isDock ? null : { bottom: bar }];

  const user = me();
  const profile = `/users/${user.id}`;
  const role = user.is_admin ? t('nav.role_admin') : t('nav.role_viewer');
  const avatar = <Avatar id={user.id} name={user.name} size={26} hasImage={user.has_image} />;
  const themeSwitch = <ThemeSwitch value={useShared(theme)} onChange={setTheme} />;

  return (
    <div
      ref={app}
      className={cn('app', layoutClass(side, isDock), space > 0 && 'has-mobile-dock', isPageSearching && 'is-page-searching')}
      style={{ '--desktop-nav-size': `${style.size}px`, '--mobile-nav-space': `${space}px` } as CSSProperties}
    >
      <header className="topbar">
        <span ref={setMenuButton} className="topbar-menu" />
        <a className="brand" href="/"><Logo size={24} /><span className="brand-name">FinStats</span></a>
        <Button
          ref={search.barControl}
          variant="icon"
          className="topbar-search"
          aria-label={t('search.label')}
          aria-keyshortcuts="Control+Space"
          onClick={(e) => search.open(e.currentTarget)}
        >
          <Icon name="search" size={18} />
        </Button>
      </header>
      <div className="desktop-nav">
        <DesktopNav
          key={style.key}
          style={style.key}
          side={side ?? undefined}
          pages={pages}
          current={here}
          label={t('shell.pages_label')}
          brand={{ href: '/', mark: <Logo size={24} />, name: 'FinStats' }}
          me={{ href: profile, avatar, name: user.name, role }}
          theme={themeSwitch}
          keys="Ctrl Space"
          pins={desktop.pins}
          onPins={(pins) => setDesktopNav({ pins })}
          insets={{ top: isDock ? bar : 0, bottom: isDock ? 0 : bar }}
          {...search.inDesktop}
        />
      </div>
      <main ref={main} className="main" tabIndex={-1}>
        <PageSearch {...search.inPage} onShowing={setPageSearching} />
        <div className="content" id="content">{children}</div>
      </main>
      <StatusBar />
      <ToTop label={t('shell.to_top')} kept={kept} onTop={() => main.current!.focus({ preventScroll: true })} />
      <div className="mobile-nav">
        <MobileNav
          key={mobileStyle}
          style={mobileStyle}
          pages={pages}
          current={here}
          open={menuOpen}
          onOpenChange={setMenuOpen}
          triggerIn={menuButton}
          label={t('shell.menu_label')}
          foot={(
            <div className="mobile-nav-foot">
              <a className="me" href={profile}>
                {avatar}
                <span className="me-text"><span className="me-name">{user.name}</span><span className="me-role">{role}</span></span>
              </a>
              {themeSwitch}
            </div>
          )}
          {...search.inMobile}
        />
      </div>
    </div>
  );
}

/** The edge of the window the desktop menu keeps, which the page is laid beside (app.css). */
function layoutClass(side: 'left' | 'right' | null, isDock: boolean): string {
  if (side) return `nav-${side}`;
  return isDock ? 'nav-dock' : 'nav-command';
}
