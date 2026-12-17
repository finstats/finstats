// Esc steps back out of a detail page. What lies over the page (a dialog, the search, a menu) swallows its own Esc before
// it gets here.

import { useListener } from './hooks';
import { canGoBack, navigate, pageBehind } from './router';
import { state } from './state';

/** Where Esc leads from a page. */
export interface Up {
  up: string;
  /** Reached from anywhere, so it returns to wherever that was rather than to `up`. */
  back?: boolean;
}

/** `upFrom` answers where Esc leads from a path; null on a top-level page. */
export function useEscBack(upFrom: (path: string) => Up | null): void {
  useListener(document, 'keydown', (e) => {
    if (e.key !== 'Escape' || e.defaultPrevented || e.metaKey || e.ctrlKey || e.altKey || e.shiftKey || !state.user) return;

    // Esc belongs to whatever you are using: leave fields and keyboard-driven widgets (charts, rows) alone.
    const using = document.activeElement;
    if (using instanceof HTMLElement && using !== document.body && !using.matches('a, button, main')) {
      if (using.matches('input, textarea')) using.blur();
      return;
    }

    const target = upFrom(location.pathname);
    if (!target) return;
    e.preventDefault();
    // Going back through history restores the list exactly as it was left (scroll position, filters).
    // Only when the entry behind this one is FinStats' own: a title opened in a new tab has none.
    if (canGoBack() && (target.back || pageBehind() === target.up)) history.back();
    else navigate(target.up);
  });
}
