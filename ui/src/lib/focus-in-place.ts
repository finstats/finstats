import { type RefObject, useEffect, useLayoutEffect, useRef } from 'react';

const nameOf = (el: Element) => el.getAttribute('aria-label') || el.textContent!.trim();

interface Held {
  el: Element;
  /** What it said when the focus came: pressed, it may say "Working…". */
  name: string;
  /** Which it is of the controls that say the same: "Dismiss…", one a row. */
  place: number;
}

/**
 * The row the keyboard was in may be gone with the answer it asked for: dismissed, resolved, restored. The focus then
 * goes to the same control of the row that took its place, not back to the top of the page. Only a focus that shows:
 * after a click there is nothing to lose.
 */
export function useFocusInPlace(box: RefObject<HTMLElement | null>): void {
  const held = useRef<Held | null>(null);
  const twinsOf = ({ el, name }: Pick<Held, 'el' | 'name'>) =>
    [...box.current!.querySelectorAll<HTMLElement>(el.tagName)].filter((other) => other === el || nameOf(other) === name);

  useEffect(() => {
    const around = box.current!;
    const onFocusIn = ({ target }: FocusEvent) => {
      const el = target as HTMLElement;
      const now = { el, name: nameOf(el) };
      held.current = el.matches(':focus-visible') ? { ...now, place: twinsOf(now).indexOf(el) } : null;
    };
    around.addEventListener('focusin', onFocusIn);
    return () => around.removeEventListener('focusin', onFocusIn);
  }, []);

  // After every drawing.
  useLayoutEffect(() => {
    const was = held.current;
    if (!was) return;
    const twins = twinsOf(was);
    if (was.el.isConnected) {
      was.place = twins.indexOf(was.el as HTMLElement);
      return;
    }
    held.current = null;
    if (document.activeElement === document.body) twins[Math.min(was.place, twins.length - 1)]?.focus({ preventScroll: true });
  });
}
