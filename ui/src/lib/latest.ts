// The two hooks that need nothing of FinStats, for what is drawn outside the app too.

import { useLayoutEffect, useRef } from 'react';

/** The latest `value`, for a timer or a listener that was started with an older one. */
export function useLatest<T>(value: T) {
  const ref = useRef(value);
  ref.current = value;
  return ref;
}

/** A listener on the window or the document while the component is there. A layout effect, like every other that stops
 *  something outside: Preact ends a plain effect only after the next paint, and until then a listener would still be
 *  called for a component whose refs are empty. */
export function useListener<K extends keyof WindowEventMap>(target: Window | Document, type: K, fn: (e: WindowEventMap[K]) => void, options?: AddEventListenerOptions): void {
  const latest = useLatest(fn);
  useLayoutEffect(() => {
    const on = (e: Event) => latest.current(e as WindowEventMap[K]);
    target.addEventListener(type, on, options);
    return () => target.removeEventListener(type, on, options);
  }, [target, type]);
}
