import { Children, isValidElement, type KeyboardEvent, type ReactNode, type RefObject, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { Icon } from '@/components/ui/icon';
import { t } from '@/lib/i18n';

export interface ShelfCardProps {
  title: string;
  sub?: string;
  /** What the row is called to a screen reader. */
  label: string;
  /** What stands after the arrows in the card's head. */
  actions?: ReactNode;
  /** The cards on the shelf, one child each, with a key. */
  children: ReactNode;
}

/** Posters in a row that scrolls sideways inside its card, by the arrows in the card's head, by the keys or by hand. */
export function ShelfCard({ title, sub, label, actions, children }: ShelfCardProps) {
  const row = useRef<HTMLUListElement>(null);
  const [glide] = useState(() => gliding(row));
  const [{ fits, atStart, atEnd }, setPlace] = useState({ fits: true, atStart: true, atEnd: true });

  function measure() {
    const list = row.current;
    if (!list) return;   // the page went while the observer had something to say
    const most = farthest(list);
    const now = { fits: most <= 4, atStart: list.scrollLeft <= 2, atEnd: list.scrollLeft >= most - 2 };
    setPlace((was) => (was.fits === now.fits && was.atStart === now.atStart && was.atEnd === now.atEnd ? was : now));
  }
  useEffect(measure);   // cards come and go, and either can bring an end into view
  useLayoutEffect(() => {
    const watch = new ResizeObserver(measure);
    watch.observe(row.current!);
    return () => watch.disconnect();
  }, []);
  useLayoutEffect(() => {
    // Not through React, whose wheel listeners cannot stop the page from scrolling.
    const list = row.current!, onWheel = (event: WheelEvent) => wheelTo(event, list, glide);
    list.addEventListener('wheel', onWheel, { passive: false });
    return () => list.removeEventListener('wheel', onWheel);
  }, []);

  const head = (
    <>
      {/* At an end an arrow stays where it is and says it is unavailable. Both go when everything fits. */}
      <span className="shelf-arrows" hidden={fits}>
        <Button variant="icon" aria-label={t('widgets.shelf.back')} aria-disabled={atStart} onClick={() => glide.page(-1)}>
          <Icon name="chevronLeft" size={16} />
        </Button>
        <Button variant="icon" aria-label={t('widgets.shelf.on')} aria-disabled={atEnd} onClick={() => glide.page(1)}>
          <Icon name="chevronRight" size={16} />
        </Button>
      </span>
      {actions}
    </>
  );
  return (
    <Card title={title} sub={sub} className="shelf-section" actions={head}>
      <ul
        ref={row}
        className="shelf"
        tabIndex={0}
        aria-label={label}
        onScroll={measure}
        onKeyDown={(event) => keyTo(event, event.currentTarget, glide)}
      >
        {Children.toArray(children).map((card, i) => <li key={isValidElement(card) ? card.key : i}>{card}</li>)}
      </ul>
    </Card>
  );
}

// ---------------------------------------------------------------- moving it
// Scrolling is done by hand. CSS scroll-snap swallowed a wheel notch that moved less than half a card (the row sprang
// back), and the browser's own arrow keys moved 40 px at a time and Home and End not at all. Everything goes through one
// glide towards a target, so fast repeated input adds up instead of restarting an animation.

const farthest = (list: HTMLElement) => Math.max(0, list.scrollWidth - list.clientWidth);

/** A poster and the gap after it, in px. */
function stepOf(list: HTMLElement): number {
  const first = list.firstElementChild;
  return first ? first.getBoundingClientRect().width + (parseFloat(getComputedStyle(list).columnGap) || 0) : 148;
}

interface Glide {
  to: (left: number) => void;
  by: (px: number) => void;
  /** By most of what is in view. */
  page: (direction: 1 | -1) => void;
}

function gliding(row: RefObject<HTMLUListElement | null>): Glide {
  let target = 0, frame = 0;

  function tick() {
    frame = 0;
    const list = row.current;
    if (!list) return;
    const before = list.scrollLeft, left = target - before;
    if (Math.abs(left) < 1.5) { list.scrollLeft = target; return; }
    list.scrollLeft = before + Math.sign(left) * Math.max(1, Math.abs(left) * 0.24);
    if (list.scrollLeft !== before) frame = requestAnimationFrame(tick);   // else it is at an edge it cannot pass
  }
  function to(left: number) {
    const list = row.current!;
    target = Math.max(0, Math.min(farthest(list), left));
    if (matchMedia('(prefers-reduced-motion: reduce)').matches) list.scrollLeft = target;
    else if (!frame) frame = requestAnimationFrame(tick);
  }
  // On its way somewhere, the next move goes on from where it is heading.
  const by = (px: number) => to((frame ? target : row.current!.scrollLeft) + px);
  const page = (direction: 1 | -1) => {
    const list = row.current!, step = stepOf(list);
    by(direction * Math.max(step, list.clientWidth - step));
  };
  return { to, by, page };
}

/** The arrow keys move one poster, Page Up and Down a screenful, Home and End to the ends; on the row or on a card in it. */
function keyTo(event: KeyboardEvent, list: HTMLElement, glide: Glide): void {
  if (event.altKey || event.ctrlKey || event.metaKey) return;
  const step = stepOf(list), screenful = list.clientWidth - step;
  const moves: Record<string, () => void> = {
    ArrowRight: () => glide.by(step),
    ArrowLeft: () => glide.by(-step),
    PageDown: () => glide.by(screenful),
    PageUp: () => glide.by(-screenful),
    Home: () => glide.to(0),
    End: () => glide.to(farthest(list)),
  };
  if (!moves[event.key]) return;
  event.preventDefault();
  moves[event.key]!();
}

/** Shift and the wheel, since a mouse has no sideways one. A trackpad's own sideways swipe and the plain wheel are the
 *  browser's, so the page still scrolls with the pointer over the row. */
function wheelTo(event: WheelEvent, list: HTMLElement, glide: Glide): void {
  if (!event.shiftKey || event.ctrlKey || event.metaKey) return;
  const turned = event.deltaX || event.deltaY;   // Chromium turns shift and wheel into deltaX, Firefox leaves it in deltaY
  if (!turned || farthest(list) <= 0) return;
  event.preventDefault();
  const unit = { [WheelEvent.DOM_DELTA_LINE]: 16, [WheelEvent.DOM_DELTA_PAGE]: list.clientWidth }[event.deltaMode] ?? 1;
  const px = Math.abs(turned * unit), step = stepOf(list);
  // One notch is one poster, like one press of an arrow key, however many pixels the browser calls a notch (48 to 100).
  // People flick several at a time, so anything more for each overshoots. The small deltas of a trackpad or a free-spinning
  // wheel scale instead, a notch's worth of them adding up to the same poster.
  glide.by(Math.sign(turned) * (px >= 30 ? step : (px * step) / 50));
}
