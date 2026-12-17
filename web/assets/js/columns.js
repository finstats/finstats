// The columns themselves, as both column charts draw them (charts.js): the lines behind them, stacked columns, a label under
// every so many. Drawn again with other data while they are on screen, they move: a column that stands for the same days goes
// to its new place, width and height, the rest of the range comes in or goes out along the same stretch of time, and the
// scale beside them moves with it. So thirty days becoming seven reads as looking closer, not as another chart.

import { s } from './dom.js';
import { lerp, morph, showing } from './morph.js';

const clamp = (v, lo = 0, hi = 1) => Math.max(lo, Math.min(hi, v));

/** A column's piece, its top corners rounded by `r`. */
function piece(x, w, y0, y1, r) {
  return r > 0.01 ? `M${x},${y0} V${y1 + r} Q${x},${y1} ${x + r},${y1} H${x + w - r} Q${x + w},${y1} ${x + w},${y1 + r} V${y0} Z` : `M${x},${y0} V${y1} H${x + w} V${y0} Z`;
}

/** Where a moment stands on an axis of columns `[{ at, cx }]` in order: between two of them in proportion, beyond the ends
 *  at the pace of the axis. */
export function placeOf(axis, at) {
  if (!axis.length) return null;
  if (axis.length === 1) return axis[0].cx;
  let i = axis.findIndex((c) => c.at >= at);
  if (i < 0) i = axis.length - 1;
  const a = axis[Math.max(0, i - 1)], b = axis[Math.max(1, i)];
  return b.at === a.at ? b.cx : a.cx + ((at - a.at) / (b.at - a.at)) * (b.cx - a.cx);
}

/**
 * `name`: which chart this is, for the one drawn after it; `before`: what the one before it shows (`takeOver`), or null. `items`: `[{ key, at, label, segs: [{ id, color, v }] }]`, left to
 * right and bottom to top; `key` is the same for the same stretch of time in two charts, `at` when it began (left out, a
 * column is matched by its key alone); `order` is the stack's, bottom first. `measure`: what the scale counts, since hours do not slide into plays.
 */
export function columns({ name, before, w, H, M, items, ticks, top, tickLabel, measure, order, labelRoom, labelEdge }) {
  const pw = w - M.l - M.r, ph = H - M.t - M.b, slot = pw / items.length, bw = Math.max(1.5, Math.min(24, slot * 0.68)), gap = bw >= 5 ? 2 : 1;
  const y = (v) => M.t + ph - (v / top) * ph, base = y(0);
  const every = Math.max(1, Math.ceil(items.length / Math.max(2, Math.floor(pw / labelRoom))));
  const next = {
    measure, y,
    bars: new Map(items.map((d, i) => {
      const cx = M.l + slot * i + slot / 2, segs = d.segs.filter((x) => x.v > 0);
      let acc = 0;
      return [d.key, { at: d.at, cx, bw, fade: 1, segs: segs.map((g, k) => {
        const y0 = y(acc); acc += g.v;
        const last = k === segs.length - 1, y1 = Math.min(y(acc) + (last ? 0 : gap), y0 - 0.75);
        return { id: g.id, color: g.color, y0, y1, r: last ? Math.min(4, bw / 2, y0 - y1) : 0 };
      }) }];
    })),
    ticks: new Map(ticks.map((v) => [v, { y: Math.round(y(v)) + 0.5, text: tickLabel(v), zero: v === 0, fade: 1 }])),
    labels: new Map(items.flatMap((d, i) => { const cx = M.l + slot * i + slot / 2; return i % every === 0 && cx + labelEdge < w ? [[d.key, { at: d.at, x: cx, text: d.label, fade: 1 }]] : []; })),
  };

  const svg = s('svg', { width: w, height: H, viewBox: `0 0 ${w} ${H}`, 'aria-hidden': 'true' });
  const clip = `columns-${Math.random().toString(36).slice(2)}`;
  const back = s('g'), under = s('g'), stack = s('g', { 'clip-path': `url(#${clip})` });
  svg.append(s('defs', null, s('clipPath', { id: clip }, s('rect', { x: M.l, y: 0, width: pw, height: H }))), back, under, stack);

  const axisOf = (view) => [...view.bars.values()].filter((b) => b.at != null);
  const [oldAxis, newAxis] = [before ? axisOf(before) : [], axisOf(next)];
  const same = before && before.measure === measure;
  const flat = (segs, at) => segs.map((g) => ({ ...g, y0: at, y1: at, r: 0 }));
  const parts = [];

  // Columns: in both, only new (they rise where their days stood on the old axis), only old (they leave along the new one).
  for (const key of new Set([...(before ? before.bars.keys() : []), ...next.bars.keys()])) {
    const a0 = before && before.bars.get(key), b0 = next.bars.get(key);
    const stays = !!b0;
    const b = b0 || { ...a0, cx: (a0.at != null && placeOf(newAxis, a0.at)) ?? a0.cx, bw, fade: 0 };
    const a = a0 || { ...b, cx: (before && b.at != null && placeOf(oldAxis, b.at)) ?? b.cx, bw: before && oldAxis.length ? oldAxis[0].bw : bw, segs: before ? flat(b.segs, base) : b.segs };
    // A kind only one of the two has starts, or ends, flat on top of what is under it there.
    const ids = [...new Map([...b.segs, ...a.segs].map((g) => [g.id, g])).values()];
    ids.sort((p, q) => order.indexOf(p.id) - order.indexOf(q.id));
    const on = (segs) => { let edge = base; return ids.map((g) => { const f = segs.find((x) => x.id === g.id); if (f) { edge = f.y1; return f; } return { ...g, y0: edge, y1: edge, r: 0 }; }); };
    const [from, to] = [on(a.segs), on(b.segs)], nodes = ids.map((g) => s('path', { style: { fill: g.color } }));
    stack.append(...nodes);
    const put = (p) => {
      const now = { at: b.at, cx: lerp(a.cx, b.cx, p), bw: lerp(a.bw, b.bw, p), fade: lerp(a.fade, b.fade, p), segs: ids.map((g, i) => ({ id: g.id, color: g.color, y0: lerp(from[i].y0, to[i].y0, p), y1: lerp(from[i].y1, to[i].y1, p), r: Math.max(0, lerp(from[i].r, to[i].r, p)) })) };
      nodes.forEach((n, i) => { const g = now.segs[i]; n.setAttribute('d', piece(now.cx - now.bw / 2, now.bw, g.y0, g.y1, Math.min(g.r, now.bw / 2))); if (!stays || n.hasAttribute('opacity')) n.setAttribute('opacity', String(now.fade)); });
      return now;
    };
    parts.push({ kind: 'bars', key, put, stays, nodes });
  }

  // The scale and the labels: one that says the same in both moves, the others change places while they fade.
  const texts = (kind, draw, startOf, endOf) => {
    const old = before ? before[kind] : new Map(), now = next[kind];
    const add = (key, a, b, stays) => {
      const nodes = draw(b);
      const put = (p) => {
        const fade = lerp(a.fade, b.fade, stays ? clamp((p - 0.25) / 0.6) : clamp(p / 0.4));
        const v = { ...b, fade: p === 1 ? b.fade : fade };
        for (const k of ['x', 'y']) if (b[k] != null) v[k] = lerp(a[k], b[k], p);
        // A label on its way past the axis is gone by the time it would stand beside the chart.
        const seen = kind === 'labels' && p < 1 ? v.fade * clamp((v.x - M.l + 16) / 16) : v.fade;
        nodes.move(v); nodes.els.forEach((n) => n.setAttribute('opacity', String(seen)));
        if (p === 1) nodes.els.forEach((n) => n.removeAttribute('opacity'));
        return v;
      };
      parts.push({ kind, key, put, stays, nodes: nodes.els });
    };
    const said = (o, n) => o && n && o.text === n.text;
    for (const [key, b] of now) {
      const o = old.get(key);
      if (said(o, b)) add(key, o, b, true);
      else add(key, before ? { ...b, ...startOf(key, b), fade: 0 } : b, b, true);
    }
    for (const [key, o] of old) if (!said(o, now.get(key))) add(key, o, { ...o, ...endOf(key, o), fade: 0 }, false);
  };
  const within = (v) => clamp(v, M.t - 12, base + 12);
  texts('ticks', (b) => {
    const line = s('line', { x1: M.l, x2: w - M.r, class: b.zero ? 'axis-line' : 'grid-line' }), text = s('text', { x: M.l - 8, class: 'tick', 'text-anchor': 'end' }, b.text);
    back.append(line, text);
    return { els: [line, text], move: (v) => { line.setAttribute('y1', v.y); line.setAttribute('y2', v.y); text.setAttribute('y', v.y + 3.5); } };
  }, (v, b) => ({ y: same ? within(before.y(v)) : b.y }), (v, o) => ({ y: same ? within(y(v)) : o.y }));
  texts('labels', (b) => {
    const text = s('text', { y: H - 6, class: 'tick', 'text-anchor': 'middle' }, b.text);
    back.append(text);
    return { els: [text], move: (v) => text.setAttribute('x', v.x) };
  }, (_, b) => ({ x: (b.at != null && placeOf(oldAxis, b.at)) ?? b.x }), (_, o) => ({ x: (o.at != null && placeOf(newAxis, o.at)) ?? o.x }));

  let now = next;
  const paint = (p) => {
    const view = { measure, y, bars: new Map(), ticks: new Map(), labels: new Map() };
    for (const part of parts) { const v = part.put(p); if (part.stays) view[part.kind].set(part.key, v); else if (p === 1) part.nodes.forEach((n) => n.remove()); }
    now = view;
  };
  const stop = before ? morph(paint) : (paint(1), () => {});
  return { svg, under, slot, bw, pw, ph, stop, shownBy: (el) => showing(name, el, () => now) };
}
