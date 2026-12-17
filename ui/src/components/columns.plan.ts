// Where the columns of a chart stand, and how one chart of them becomes the next: a column that stands for the same days
// goes to its new place, width and height, the rest of the range comes in or goes out along the same stretch of time, and
// the scale beside them moves with it. So thirty days becoming seven reads as looking closer, not as another chart. Pure.

import { clamp, lerp, type Way } from '@/lib/morph';
import type { Box } from './charts/plot';

export interface ColumnItem {
  /** The same for the same stretch of time in two charts. */
  key: string;
  /** When it began, in ms; without it a column is matched by its key alone. */
  at?: number;
  label: string;
  /** What is stacked in it, bottom first and the same ones in every column; nothing is drawn of a 0. */
  parts: { key: string; color: string; value: number }[];
}

/** What a chart of columns is made from. The same object while it is the same data. */
export interface ColumnData {
  items: ColumnItem[];
  /** What stands on the scale, upwards from 0; the last is its top. */
  ticks: { value: number; text: string }[];
  /** What the scale counts: hours do not slide into plays. */
  measure: string;
  /** How far apart labels are kept, and how much of the last one lies beyond the middle of its column, in px. */
  labels: { apart: number; beyond: number };
}

/** Anything that comes or goes: how much of it is there, and whether it is on its way out. */
interface Passing { fade: number; leaving?: boolean }
/** A part of a column, in px from the top: its foot, its head, and how round its upper corners are. `rank` is its place
 *  among all that may be stacked, so two columns agree on what lies over what. */
interface Piece { key: string; rank: number; color: string; foot: number; head: number; round: number }
interface Bar extends Passing { at?: number; x: number; width: number; pieces: Piece[] }
interface Tick extends Passing { value: number; text: string; y: number }
interface Label extends Passing { at?: number; text: string; x: number }

/** A chart of columns as it is drawn at one moment. `x` is always a middle. */
export interface Columns {
  data: ColumnData;
  box: Box;
  bars: Map<string, Bar>;
  ticks: Map<string, Tick>;
  labels: Map<string, Label>;
}

/** How much of the axis each of `count` columns has, how wide it is drawn, its middle, and the band over it, which is a
 *  little wider than a thin column. */
export function columnsIn(box: Box, count: number) {
  const slot = (box.right - box.left) / count;
  const width = Math.max(1.5, Math.min(24, slot * 0.68));
  const band = Math.max(slot, width + 4);
  const middle = (i: number) => box.left + slot * i + slot / 2;
  return { width, middle, band: (i: number) => ({ x: middle(i) - band / 2, width: band }) };
}

const topOf = ({ ticks }: ColumnData) => ticks[ticks.length - 1]!.value || 1;
const yIn = (data: ColumnData, box: Box) => (value: number) => box.bottom - (value / topOf(data)) * (box.bottom - box.top);

/** The chart of `data` at rest. */
export function laidOut(data: ColumnData, box: Box): Columns {
  const { items, ticks, labels } = data;
  const { width, middle } = columnsIn(box, items.length);
  const y = yIn(data, box);
  const every = Math.max(1, Math.ceil(items.length / Math.max(2, Math.floor((box.right - box.left) / labels.apart))));
  const labelled = items
    .map((item, i) => ({ item, x: middle(i) }))
    .filter(({ x }, i) => i % every === 0 && x + labels.beyond < box.width);

  return {
    data,
    box,
    bars: new Map(items.map(({ key, at, parts }, i) => (
      [key, { at, x: middle(i), width, fade: 1, pieces: stacked(parts, width, y) }]
    ))),
    // Two that stand for the same and say the same are one that moves; of two that do not, one goes and the other comes.
    ticks: new Map(ticks.map(({ value, text }) => [`${value} ${text}`, { value, text, y: Math.round(y(value)) + 0.5, fade: 1 }])),
    labels: new Map(labelled.map(({ item: { key, at, label }, x }) => [`${key} ${label}`, { at, text: label, x, fade: 1 }])),
  };
}

/** The parts of one column on top of each other, with a line of ground between them; only the upper one is rounded. */
function stacked(parts: ColumnItem['parts'], width: number, y: (value: number) => number): Piece[] {
  const gap = width >= 5 ? 2 : 1;
  const drawn = parts.map((part, rank) => ({ ...part, rank })).filter(({ value }) => value > 0);
  let below = 0;
  return drawn.map(({ key, rank, color, value }, i) => {
    const last = i === drawn.length - 1;
    const foot = y(below);
    below += value;
    const head = Math.min(y(below) + (last ? 0 : gap), foot - 0.75);   // too little to see still shows that it is there
    return { key, rank, color, foot, head, round: last ? Math.min(4, width / 2, foot - head) : 0 };
  });
}

type Axis = { at?: number; x: number }[];
const axisOf = ({ bars }: Columns): Axis => [...bars.values()].filter((bar) => bar.at !== undefined && !bar.leaving);

/** Where a moment stands on an axis of columns in order: between two of them in proportion, beyond the ends at the pace of
 *  the axis. Null when the moment, or the axis, is not one of time. */
export function placeOf(axis: Axis, at: number | undefined): number | null {
  if (!axis.length || at === undefined) return null;
  if (axis.length === 1) return axis[0]!.x;
  const after = axis.findIndex((column) => column.at! >= at);
  const i = after < 0 ? axis.length - 1 : after;
  const a = axis[Math.max(0, i - 1)]!, b = axis[Math.max(1, i)]!;
  return b.at === a.at ? b.x : a.x + ((at - a.at!) / (b.at! - a.at!)) * (b.x - a.x);
}

/** Everything in either of two, each with where it starts and where it ends: what is new starts as `enter` says, and what
 *  is no more ends as `leave` says. */
function pairs<T extends Passing>(from: Map<string, T>, to: Map<string, T>, enter: (it: T) => T, leave: (it: T) => T) {
  type Pair = [key: string, a: T, b: T];
  const staying = [...to].map(([key, it]): Pair => [key, from.get(key) ?? enter(it), it]);
  const going = [...from].filter(([key]) => !to.has(key));
  return [...staying, ...going.map(([key, it]): Pair => [key, it, { ...leave(it), fade: 0, leaving: true }])];
}

/** Words change places while they fade: what goes is gone early, and what comes waits until there is room. */
const wordsFade = (a: Passing, b: Passing, p: number) => lerp(a.fade, b.fade, b.leaving ? clamp(p / 0.4) : clamp((p - 0.25) / 0.6));

/** `bar` where its days stand in another chart, as wide as the columns there. */
const standingOn = ({ bars }: Columns, axis: Axis, bar: Bar): Bar => ({
  ...bar,
  x: placeOf(axis, bar.at) ?? bar.x,
  width: bars.values().next().value?.width ?? bar.width,
});

export const columnsWay: Way<Columns> = (from, to) => {
  if (from.data === to.data) return null;   // another width is no other data

  const { box } = to;
  const before = axisOf(from), after = axisOf(to);
  // A new column rises where its days stood on the old axis, and one that goes leaves along the new one.
  const rising = (bar: Bar) => ({ ...standingOn(from, before, bar), pieces: bar.pieces.map((piece) => flatAt(box.bottom, piece)) });
  const bars = pairs(from.bars, to.bars, rising, (bar) => standingOn(to, after, bar))
    .map(([key, a, b]) => ({ key, a, b, pieces: piecePairs(a.pieces, b.pieces, box.bottom) }));

  // The lines of the scale go to where they stand on the other one, as far as the plot reaches, when both count the same.
  const same = from.data.measure === to.data.measure;
  const onScale = ({ data }: Columns) => (tick: Tick) => {
    const y = same ? clamp(yIn(data, box)(tick.value), box.top - 12, box.bottom + 12) : tick.y;
    return { ...tick, y };
  };
  const ticks = pairs(from.ticks, to.ticks, (tick) => ({ ...onScale(from)(tick), fade: 0 }), onScale(to));

  const onAxis = (axis: Axis) => (label: Label) => ({ ...label, x: placeOf(axis, label.at) ?? label.x });
  const labels = pairs(from.labels, to.labels, (label) => ({ ...onAxis(before)(label), fade: 0 }), onAxis(after));

  const barAt = (a: Bar, b: Bar, pieces: [Piece, Piece][], p: number): Bar => ({
    ...b,
    x: lerp(a.x, b.x, p),
    width: lerp(a.width, b.width, p),
    fade: lerp(a.fade, b.fade, p),
    pieces: pieces.map(([c, d]) => ({
      ...d,
      foot: lerp(c.foot, d.foot, p),
      head: lerp(c.head, d.head, p),
      round: Math.max(0, lerp(c.round, d.round, p)),
    })),
  });
  return (p) => ({
    data: to.data,
    box,
    bars: present(bars.map(({ key, a, b, pieces }) => [key, barAt(a, b, pieces, p)])),
    ticks: present(ticks.map(([key, a, b]) => [key, { ...b, y: lerp(a.y, b.y, p), fade: wordsFade(a, b, p) }])),
    labels: present(labels.map(([key, a, b]) => [key, { ...b, x: lerp(a.x, b.x, p), fade: wordsFade(a, b, p) }])),
  });
};

/** What has faded away is gone: the next chart does not find it there and bring it back from where it went. */
const present = <T extends Passing>(all: [string, T][]) => new Map(all.filter(([, { fade, leaving }]) => !leaving || fade > 0.01));

const flatAt = (y: number, piece: Piece): Piece => ({ ...piece, foot: y, head: y, round: 0 });

/** The parts of either of two columns, bottom first, as each is in both: one that only one of them has is flat on top of
 *  what is under it in the other. */
function piecePairs(from: Piece[], to: Piece[], ground: number): [Piece, Piece][] {
  const only = from.filter((piece) => !to.some(({ key }) => key === piece.key));
  const order = [...to, ...only].sort((a, b) => a.rank - b.rank);
  const standing = (pieces: Piece[]) => {
    let edge = ground;
    return order.map((piece) => {
      const own = pieces.find(({ key }) => key === piece.key);
      if (own) edge = own.head;
      return own ?? flatAt(edge, piece);
    });
  };
  const before = standing(from);
  return standing(to).map((piece, i) => [before[i]!, piece]);
}
