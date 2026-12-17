// Chapters fade up as they arrive on screen, their parts one after the other, and their figures count up once.

import { createContext, type RefObject, useContext, useLayoutEffect, useRef, useState } from 'react';
import { num } from '@/lib/format';
import { stillMotion } from '@/finui/use-overlay';

/** Content is only ever hidden (app.css, under `.rc-anim`) when something will reveal it. */
export const reveals = () => typeof IntersectionObserver === 'function' && !stillMotion();

const Revealed = createContext(false);
export const RevealedProvider = Revealed.Provider;

/** Whether `ref` has been on screen while it showed `period`: another year arrives anew. */
export function useReveal<T extends HTMLElement>(period?: string) {
  const ref = useRef<T>(null);
  const [seen, setSeen] = useState<{ period?: string } | null>(null);

  useLayoutEffect(() => {
    if (!reveals()) return setSeen({ period });
    const observer = new IntersectionObserver((entries) => {
      if (!entries.some((entry) => entry.isIntersecting)) return;
      observer.disconnect();
      setSeen({ period });
    }, { threshold: 0.12, rootMargin: '0px 0px -6% 0px' });
    observer.observe(ref.current!);
    return () => observer.disconnect();
  }, [period]);

  return { ref, shown: seen !== null && seen.period === period };
}

/** Numbers what matches `selector` in `box`, in the order it stands there, as `property`: app.css lets them in one after
 *  the other by it, whichever component drew them. */
export function useTurns(box: RefObject<HTMLElement | null>, selector: string, property: `--${string}`, wanted = true) {
  useLayoutEffect(() => {
    if (!wanted) return;
    box.current!.querySelectorAll<HTMLElement>(selector).forEach((el, i) => el.style.setProperty(property, String(i)));
  }, [wanted]);
}

const COUNT_MS = 900;
const eased = (k: number) => 1 - (1 - k) ** 3;

/** A number that counts up once, the first time its chapter scrolls into view. */
export function CountUp({ to, format = num }: { to: number | null | undefined; format?: (n: number) => string }) {
  const end = Number(to) || 0;
  const revealed = useContext(Revealed);
  const [share, setShare] = useState(1);

  useLayoutEffect(() => {
    if (!revealed || end <= 0 || stillMotion()) return;
    const start = performance.now();
    let frame = 0;
    const step = (now: number) => {
      // A frame's time is when it began, which can be before this did.
      const k = Math.max(0, Math.min(1, (now - start) / COUNT_MS));
      setShare(eased(k));
      if (k < 1) frame = requestAnimationFrame(step);
    };
    setShare(0);
    frame = requestAnimationFrame(step);
    return () => cancelAnimationFrame(frame);
  }, [revealed, end]);

  return <span className="rc-count">{format(end * share)}</span>;
}
