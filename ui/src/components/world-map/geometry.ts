// Where things are on the map: pure rules, in map units (the whole world is 2000 wide) and px.

/** The closest zoom, in map units. */
export const CLOSEST = 70;

/** `/assets/geo/world.json`: every country's outline, projected ahead of time by tools/make-world-map.py. */
export interface World {
  width: number;
  height: number;
  /** What the projection was drawn with, so that a dot lands where the outlines say it is. */
  top: number;
  scale: number;
  countries: { c?: string | null; n: string; d: string }[];
}
export interface Place { latitude: number; longitude: number }
/** A point of the map, in its own units. */
export type Spot = readonly [x: number, y: number];
/** A part of the map. */
export interface Area { x: number; y: number; w: number; h: number }
/** The frame the map is seen through, in px. */
export interface Size { w: number; h: number }

export const isPlace = (at: { latitude?: number | null; longitude?: number | null }): at is Place =>
  Number.isFinite(at.latitude) && Number.isFinite(at.longitude);

/** Mercator, as the outlines are drawn: north is straight up wherever you zoom. */
export function project(world: World, { latitude, longitude }: Place): Spot {
  const phi = (Math.max(-85, Math.min(85, latitude)) * Math.PI) / 180;
  return [
    ((longitude * Math.PI) / 180) * world.scale + world.width / 2,
    -Math.log(Math.tan(Math.PI / 4 + phi / 2)) * world.scale - world.top,
  ];
}

const aspectOf = ({ w, h }: Size) => (w > 0 && h > 0 ? w / h : 2);
export const unitsPerPx = (area: Area, size: Size): number => area.w / Math.max(1, size.w);

const between = (value: number, low: number, high: number) => Math.min(Math.max(value, low), high);

/** `area` in the shape of the frame, no closer than CLOSEST and with the world in sight: centred when it is smaller than
 *  the frame, otherwise with at most a third of the frame empty sea, so that a dot in the far north can still sit in the
 *  middle of a tall phone screen. */
export function clamped(area: Area, world: World, size: Size): Area {
  const aspect = aspectOf(size);
  const w = between(area.w, CLOSEST, Math.max(world.width, world.height * aspect));
  const h = w / aspect;

  const along = (start: number, length: number, shown: number, whole: number) => {
    if (shown >= whole) return (whole - shown) / 2;
    const sea = shown * 0.35;
    return between(start + length / 2 - shown / 2, -sea, whole - shown + sea);
  };
  return { x: along(area.x, area.w, w, world.width), y: along(area.y, area.h, h, world.height), w, h };
}

export interface Fit {
  /** How much wider than the points themselves. */
  pad?: number;
  /** No closer than this, in map units. */
  minWidth?: number;
}

/** The area that shows every one of `spots`; the whole world when there are none. */
export function areaAround(spots: Spot[], world: World, size: Size, { pad = 1.35, minWidth = 420 }: Fit = {}): Area {
  if (!spots.length) return { x: 0, y: 0, w: world.width, h: world.height };
  const xs = spots.map(([x]) => x), ys = spots.map(([, y]) => y);
  const left = Math.min(...xs), right = Math.max(...xs), top = Math.min(...ys), bottom = Math.max(...ys);
  const aspect = aspectOf(size);
  const w = Math.max((right - left) * pad, (bottom - top) * pad * aspect, minWidth);
  const h = w / aspect;
  return { x: (left + right) / 2 - w / 2, y: (top + bottom) / 2 - h / 2, w, h };
}

/** `factor` times as much of the map, with `at` (the middle, unless told) staying where it is. */
export function zoomed(area: Area, factor: number, at: Spot = [area.x + area.w / 2, area.y + area.h / 2]): Area {
  return {
    x: at[0] - (at[0] - area.x) * factor,
    y: at[1] - (at[1] - area.y) * factor,
    w: area.w * factor,
    h: area.h * factor,
  };
}

/** How the picture drawn for `drawn` is moved and scaled to show `view`. */
export function shiftOf(drawn: Area, view: Area, size: Size) {
  return {
    x: ((drawn.x - view.x) / view.w) * size.w,
    y: ((drawn.y - view.y) / view.h) * size.h,
    scale: drawn.w / view.w,
  };
}

/** Past the margin drawn around the frame there is nothing to move into sight, and scaled too far it looks it. */
export function isWithinDrawn(drawn: Area, view: Area, size: Size): boolean {
  const { x, y, scale } = shiftOf(drawn, view, size);
  return scale >= 0.55 && scale <= 1.9 && Math.abs(x) <= size.w * 0.45 && Math.abs(y) <= size.h * 0.45;
}

/** What is drawn for an area: half a frame more on every side, so that a drag uncovers land rather than empty sea. */
export const withMargin = ({ x, y, w, h }: Area): Area => ({ x: x - w / 2, y: y - h / 2, w: w * 2, h: h * 2 });

// ---------------------------------------------------------------- dots

export const radiusPx = (weight: number): number => Math.min(17, 4.5 + Math.sqrt(Math.max(1, weight)) * 0.9);

interface Weighted { kind: string; spot: Spot; weight: number }
export interface Cluster<P extends Weighted> { kind: P['kind']; spot: Spot; weight: number; members: P[] }

/** Dots of a kind that would sit on top of each other become one, until the zoom pulls them apart. The heaviest first. */
export function clusters<P extends Weighted>(points: P[], perPx: number): Cluster<P>[] {
  const out: Cluster<P>[] = [];
  for (const point of points.toSorted((a, b) => b.weight - a.weight)) {
    const near = out.find((group) => {
      const apart = Math.hypot(group.spot[0] - point.spot[0], group.spot[1] - point.spot[1]) / perPx;
      return group.kind === point.kind && apart < (radiusPx(group.weight) + radiusPx(point.weight)) * 0.75;
    });
    if (near) {
      near.members.push(point);
      near.weight += point.weight;
    } else {
      out.push({ kind: point.kind, spot: point.spot, weight: point.weight, members: [point] });
    }
  }
  return out;
}

/** The line of a journey, bowed to the north so that it is not taken for a border. */
export function arcPath([ax, ay]: Spot, [bx, by]: Spot): string {
  const bow = Math.hypot(bx - ax, by - ay) * 0.18;
  return `M${ax},${ay}Q${(ax + bx) / 2},${(ay + by) / 2 - bow} ${bx},${by}`;
}
