// Where search lives: FinUI's, never a dialog. In the menu, the menu holds it (it grows out of the menu's own search into
// the place the style has); in the page, it takes the page's place under the menu. The choice is this browser's
// (Settings → Appearance).

import { type ReactNode, type RefObject, useEffect, useRef, useState } from 'react';
import { FinStatsSearch } from '@/components/search';
import { grow, shrink } from '@/components/ui/search';
import { focusQuietly, useHostedSearch } from '@/finui/use-hosted-search';
import { useListener } from '@/lib/hooks';
import { navigate, onRouteChange } from '@/lib/router';
import { searchMode } from '@/lib/state';

type Where = 'desktop' | 'mobile' | 'page';

/** What opens a search, or is the menu that holds it: a press there is not one beside it. */
const ITS_OWN = '.fui-mobile-nav, .topbar-search, .fui-desktop-nav__search-btn, .fui-desktop-nav__trigger';

/** Below this width there is a top bar and a phone's menu (app.css). */
export const NARROW = '(max-width: 820px)';

export function useSearchHost() {
  const [where, setWhere] = useState<Where | null>(null);
  const [returnFocus, setReturnFocus] = useState(true);
  const panel = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const menuControl = useRef<HTMLButtonElement>(null);
  const barControl = useRef<HTMLButtonElement>(null);
  const from = useRef<HTMLElement | null>(null);

  /** `pressed`: the control that asked for it. Without one (a shortcut) it comes out of the menu's own search, or out of
   *  the top bar's on a phone. */
  function open(pressed?: HTMLElement) {
    if (where) { input.current?.focus({ preventScroll: true }); return; }
    const narrow = matchMedia(NARROW).matches;
    from.current = pressed ?? (narrow ? barControl : menuControl).current;
    if (searchMode() === 'page') setWhere('page');
    else setWhere(narrow ? 'mobile' : 'desktop');
  }
  /** `restore` gives the focus back to what had it (Esc); a page chosen does not. */
  function close(restore: boolean) {
    setReturnFocus(restore);
    setWhere(null);
  }

  useEffect(() => onRouteChange(() => close(false)), []);
  // A press anywhere else gives up, as Esc does: the search is part of the page, not a dialog that holds it.
  useListener(document, 'pointerdown', (e) => {
    if (!where || !(e.target instanceof Element) || panel.current?.contains(e.target) || e.target.closest(ITS_OWN)) return;
    close(false);
  }, { capture: true });

  const search = (
    <FinStatsSearch
      ref={panel}
      inputRef={input}
      onPick={(href) => { close(false); navigate(href); }}
      onEscape={() => close(true)}
    />
  );
  return {
    open,
    /** For the desktop menu, the phone's, the top bar's button, and <PageSearch>. */
    inDesktop: { onSearch: open, search: where === 'desktop' ? search : null, returnFocus, searchControl: menuControl },
    inMobile: { onSearch: open, search: where === 'mobile' ? search : null, returnFocus, searchFrom: barControl, onSearchEnd: () => setWhere(null) },
    inPage: { search: where === 'page' ? search : null, returnFocus, panel, from },
    barControl,
    isInPage: where === 'page',
  };
}

interface PageSearchProps {
  /** The open search; taken away, it closes back into `from`. */
  search: ReactNode;
  returnFocus: boolean;
  panel: RefObject<HTMLElement | null>;
  from: RefObject<HTMLElement | null>;
  /** The search has taken the page's place, or gives it back. */
  onShowing: (showing: boolean) => void;
}

/** The place in the page where search opens. */
export function PageSearch({ search, returnFocus, panel, from, onShowing }: PageSearchProps) {
  const host = useRef<HTMLDivElement>(null);
  const back = useRef<HTMLElement | null>(null);

  const shown = useHostedSearch(search, {
    open() {
      // What had the keyboard's focus (a control pressed, or the place Ctrl+Space was pressed in) is where Esc gives it
      // back; a click's focus is let go (desktop-nav's rule: handed back after a key, it is the keyboard's).
      back.current = document.querySelector<HTMLElement>(':focus-visible');
      grow({ from: from.current, host, panel, fresh: true, show: () => onShowing(true) });
      window.scrollTo(0, 0);
      panel.current?.querySelector('input')?.focus({ preventScroll: true });
    },
    async close() {
      await shrink({ to: from.current, host, panel, gone: true, show: () => onShowing(true), hide: () => onShowing(false) });
      // Not the menu's search for Ctrl+Space: a rail holds itself open while the focus is in it.
      if (returnFocus && back.current?.isConnected) focusQuietly(back.current);
    },
  });

  return <div ref={host} className="page-search">{shown}</div>;
}
