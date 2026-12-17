// What of the map is in sight, and the hands on it: drag, Ctrl and the wheel (which is also what a touchpad's pinch is),
// double click and the keys.
//
// How it stays smooth. The coastline is 445 kB of path, and drawing it again is what costs: every change of the viewBox
// rasterises all of it. So during a drag or a zoom the picture already drawn is only moved and scaled (a CSS transform,
// which the GPU does), and the map is drawn again once, when the gesture settles. `view` is what the frame shows, `drawn`
// what the SVG was last drawn for; between the two is the transform.

import {
  type KeyboardEvent,
  type MouseEvent,
  type PointerEvent,
  type RefObject,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from 'react';
import { useLatest } from '@/lib/hooks';
import {
  type Area, areaAround, clamped, type Fit, isWithinDrawn, shiftOf, type Size, type Spot, unitsPerPx, type World, zoomed,
} from '@/components/world-map/geometry';

/** A gesture has settled when nothing has moved for this long. */
const SETTLE_MS = 160;
const HINT_MS = 1400;
/** A press that moves less than this is a press, not a drag. */
const DRAG_PX = 3;

interface Shown { view: Area; drawn: Area }
interface Drag { x: number; y: number; from: Area; moved: boolean }

export interface MapView {
  frame: RefObject<HTMLDivElement | null>;
  size: Size;
  /** What the SVG is drawn for; nothing before the world is here. */
  drawn: Area | null;
  /** Moves what is drawn to where it should be seen; '' once it is drawn there. */
  transform: string;
  dragging: boolean;
  /** Somebody turned the wheel without Ctrl: say how to zoom. */
  hint: boolean;
  /** The point of the map under the pointer; nothing while it is being dragged. */
  spotAt: (event: MouseEvent) => Spot | null;
  /** Where a spot is in the window, in px. */
  onScreen: (spot: Spot) => { x: number; y: number } | null;
  zoom: (factor: number) => void;
  fit: (spots: Spot[], how?: Fit) => void;
  /** For the SVG. */
  gestures: {
    onPointerDown: (event: PointerEvent<SVGSVGElement>) => void;
    onPointerMove: (event: PointerEvent<SVGSVGElement>) => void;
    onPointerUp: () => void;
    onPointerCancel: () => void;
    onDoubleClick: (event: MouseEvent<SVGSVGElement>) => void;
    onKeyDown: (event: KeyboardEvent<SVGSVGElement>) => void;
  };
}

/** `home` brings back the opening view, for the key 0. */
export function useMapView(world: World | null, home: () => void): MapView {
  const frame = useRef<HTMLDivElement>(null);
  const size = useSize(frame);
  const [shown, setShown] = useState<Shown | null>(null);
  const drag = useRef<Drag | null>(null);
  const [dragging, setDragging] = useState(false);

  /** Goes to another area: now, or by moving what is drawn until the gesture settles. */
  function move(to: (view: Area) => Area, { now = false } = {}) {
    if (!world) return;
    setShown((was) => {
      if (!was) return was;
      const view = clamped(to(was.view), world, size);
      return { view, drawn: now || !isWithinDrawn(was.drawn, view, size) ? view : was.drawn };
    });
  }
  const settle = () => setShown((was) => was && { view: was.view, drawn: was.view });

  useEffect(() => {
    if (!shown || shown.view === shown.drawn || dragging) return;
    const timer = setTimeout(settle, SETTLE_MS);
    return () => clearTimeout(timer);
  }, [shown, dragging]);
  // Another size is another shape of the same place.
  useLayoutEffect(() => move((view) => view, { now: true }), [size]);

  function fit(spots: Spot[], how?: Fit) {
    if (!world) return;
    const view = clamped(areaAround(spots, world, size, how), world, size);
    setShown({ view, drawn: view });
  }

  function spotIn(view: Area, { clientX, clientY }: { clientX: number; clientY: number }): Spot {
    const { left, top, width, height } = frame.current!.getBoundingClientRect();
    return [view.x + ((clientX - left) / width) * view.w, view.y + ((clientY - top) / height) * view.h];
  }
  function onScreen([x, y]: Spot) {
    if (!shown) return null;
    const { left, top, width, height } = frame.current!.getBoundingClientRect();
    const { view } = shown;
    return { x: left + ((x - view.x) / view.w) * width, y: top + ((y - view.y) / view.h) * height };
  }

  const hint = useWheel(frame, (event) => move((view) => zoomed(view, event.deltaY > 0 ? 1.25 : 0.8, spotIn(view, event))));

  function onPointerDown(event: PointerEvent<SVGSVGElement>) {
    if (!shown || event.button !== 0 || (event.target as Element).closest('[role="button"]')) return;
    drag.current = { x: event.clientX, y: event.clientY, from: shown.view, moved: false };
    event.currentTarget.setPointerCapture(event.pointerId);
  }
  function onPointerMove(event: PointerEvent<SVGSVGElement>) {
    const held = drag.current;
    if (!held) return;
    const dx = event.clientX - held.x, dy = event.clientY - held.y;
    if (Math.abs(dx) + Math.abs(dy) > DRAG_PX) {
      held.moved = true;
      setDragging(true);
    }
    if (!held.moved) return;
    const perPx = unitsPerPx(held.from, size);
    move(() => ({ ...held.from, x: held.from.x - dx * perPx, y: held.from.y - dy * perPx }));
  }
  /** Let go: the map is drawn where it was left. */
  function endDrag() {
    if (drag.current?.moved) settle();
    drag.current = null;
    setDragging(false);
  }

  function onKeyDown(event: KeyboardEvent<SVGSVGElement>) {
    if (event.target !== event.currentTarget) return;
    const act = KEYS[event.key];
    if (!act && event.key !== '0') return;
    event.preventDefault();
    if (act) move(act); else home();
  }

  return {
    frame,
    size,
    drawn: shown?.drawn ?? null,
    transform: shown && shown.view !== shown.drawn ? transformOf(shown, size) : '',
    dragging,
    hint,
    spotAt: (event) => (shown && !drag.current ? spotIn(shown.view, event) : null),
    onScreen,
    zoom: (factor) => move((view) => zoomed(view, factor)),
    fit,
    gestures: {
      onPointerDown,
      onPointerMove,
      onPointerUp: endDrag,
      onPointerCancel: endDrag,
      onDoubleClick: (event) => move((view) => zoomed(view, 0.5, spotIn(view, event))),
      onKeyDown,
    },
  };
}

const step = (right: number, down: number) => (view: Area): Area =>
  ({ ...view, x: view.x + right * view.w * 0.15, y: view.y + down * view.w * 0.15 });
const closer = (view: Area) => zoomed(view, 0.7);
const further = (view: Area) => zoomed(view, 1.4);

const KEYS: Record<string, (view: Area) => Area> = {
  ArrowLeft: step(-1, 0),
  ArrowRight: step(1, 0),
  ArrowUp: step(0, -1),
  ArrowDown: step(0, 1),
  '+': closer,
  '=': closer,
  '-': further,
  _: further,
};

function transformOf({ view, drawn }: Shown, size: Size): string {
  const { x, y, scale } = shiftOf(drawn, view, size);
  return `translate(${x.toFixed(1)}px, ${y.toFixed(1)}px) scale(${scale.toFixed(4)})`;
}

/** How large the frame is, now and whenever that changes. */
function useSize(frame: RefObject<HTMLElement | null>): Size {
  const [size, setSize] = useState<Size>({ w: 0, h: 0 });
  useLayoutEffect(() => {
    const measure = () => {
      const { width: w, height: h } = frame.current!.getBoundingClientRect();
      setSize((was) => (was.w === w && was.h === h ? was : { w, h }));
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(frame.current!);
    return () => observer.disconnect();
  }, []);
  return size;
}

/** Ctrl and the wheel zoom. Without Ctrl the wheel belongs to the page, since a map that eats scrolling traps people on
 *  it; then this answers true for a moment, to say how it is done. */
function useWheel(frame: RefObject<HTMLElement | null>, onZoom: (event: WheelEvent) => void): boolean {
  const latest = useLatest(onZoom);
  const [hint, setHint] = useState(0);

  useLayoutEffect(() => {
    const onWheel = (event: WheelEvent) => {
      if (!event.ctrlKey && !event.metaKey) return setHint((turns) => turns + 1);
      event.preventDefault();
      latest.current(event);
    };
    // Not passive, or the browser would zoom the page as well.
    const el = frame.current!;
    el.addEventListener('wheel', onWheel, { passive: false });
    return () => el.removeEventListener('wheel', onWheel);
  }, []);

  useEffect(() => {
    if (!hint) return;
    const timer = setTimeout(() => setHint(0), HINT_MS);
    return () => clearTimeout(timer);
  }, [hint]);

  return hint > 0;
}
