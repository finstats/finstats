// The world, hand-drawn like every other chart here: country outlines (Natural Earth, projected ahead of time) and dots
// placed with the same projection. No tiles, no map service: nothing about a place ever leaves the browser.

import {
  memo, type PointerEvent, type ReactNode, type Ref, useEffect, useImperativeHandle, useMemo, useRef, useState,
} from 'react';
import { Button } from '@/components/ui/button';
import { Icon } from '@/components/ui/icon';
import { hideTip, showTip, tipShown } from '@/components/ui/tooltip';
import { cn } from '@/finui/cn';
import type { IconName } from '@/finui/icons';
import { num } from '@/lib/format';
import { t } from '@/lib/i18n';
import { countryName } from '@/components/world-map/countries';
import {
  arcPath, type Area, CLOSEST, type Cluster, clusters, isPlace, type Place, project, radiusPx, type Spot, unitsPerPx,
  withMargin, type World,
} from '@/components/world-map/geometry';
import { useMapView } from '@/components/world-map/use-map-view';
import { useWorld } from '@/components/world-map/use-world';

export { countryName };

// In the order they lie on each other, the last on top.
const KINDS = {
  home: { label: t('worldmap.kinds.home'), className: 'wm-home' },
  remote: { label: t('worldmap.kinds.remote'), className: 'wm-remote' },
  failed: { label: t('worldmap.kinds.failed'), className: 'wm-failed' },
  live: { label: t('plays_table.playing_now'), className: 'wm-live' },
};
export type PointKind = keyof typeof KINDS;
const KIND_ORDER = Object.keys(KINDS) as PointKind[];

export interface MapPoint extends Place {
  id: string;
  kind: PointKind;
  /** How much happened there: the size of its dot. */
  weight: number;
  label: string;
  /** Said when it is pointed at: a <PlaceTip>. */
  tip: ReactNode;
}
type Placed = MapPoint & { spot: Spot };
type Dot = Cluster<Placed>;
type Journey = [from: Spot, to: Spot];

export interface WorldMapHandle {
  /** Brings places into view; with `line`, two of them joined by one. */
  show: (places: Partial<Place>[], options?: { line?: boolean }) => void;
}

export interface WorldMapProps {
  points: MapPoint[];
  /** The codes of the countries to mark. */
  countries?: string[];
  onPick?: (point: MapPoint) => void;
  ref?: Ref<WorldMapHandle>;
}

export function WorldMap({ points, countries = [], onPick, ref }: WorldMapProps) {
  const { world, error } = useWorld();
  const [journey, setJourney] = useState<Journey | null>(null);
  const placed = useMemo(
    () => (world ? points.filter(isPlace).map((point) => ({ ...point, spot: project(world, point) })) : []),
    [world, points],
  );

  const map = useMapView(world, showAll);
  const { frame, drawn, size } = map;
  const perPx = drawn ? unitsPerPx(drawn, size) : 1;
  const dots = useMemo(
    () => clusters(placed, perPx).sort((a, b) => KIND_ORDER.indexOf(a.kind) - KIND_ORDER.indexOf(b.kind) || b.weight - a.weight),
    [placed, perPx],
  );
  const tips = useDotTips(dots, perPx, map);

  // The view is about the people: failed sign-ins come from everywhere and would always make it the whole world.
  function showAll() {
    const people = placed.filter((point) => point.kind !== 'failed');
    map.fit((people.length ? people : placed).map((point) => point.spot));
  }
  function startOver() {
    setJourney(null);
    showAll();
  }
  const places = placed.map((point) => point.spot.join()).join(' ');
  useEffect(startOver, [world, places]);

  useImperativeHandle(ref, () => ({
    show(wanted, { line = false } = {}) {
      if (!world) return;
      const spots = wanted.filter(isPlace).map((place) => project(world, place));
      const [from, to] = spots;
      setJourney(line && from && to ? [from, to] : null);
      map.fit(spots, { pad: 1.7, minWidth: spots.length > 1 ? 160 : 260 });
      frame.current?.scrollIntoView({ block: 'nearest', behavior: 'smooth' });
    },
  }));

  function pick({ members }: Dot) {
    if (members.length === 1) onPick?.(members[0]!);
    else map.fit(members.map((member) => member.spot), { pad: 1.8, minWidth: CLOSEST });
  }

  return (
    <div className="wm">
      <div ref={frame} className="wm-frame" data-view={drawn ? inNumbers(drawn) : undefined}>
        <div className="wm-stage" style={{ transform: map.transform }}>
          <svg
            className={cn('wm-svg', map.dragging && 'is-dragging')}
            role="group"
            aria-label={t('worldmap.aria')}
            tabIndex={0}
            viewBox={drawn ? inNumbers(withMargin(drawn)) : undefined}
            {...map.gestures}
            onPointerMove={(event) => { map.gestures.onPointerMove(event); tips.onPointerMove(event); }}
            onPointerLeave={tips.onPointerLeave}
          >
            <Lands world={world} marked={countries.join()} />
            <g className="wm-routes">{journey && <Route journey={journey} perPx={perPx} />}</g>
            <g className="wm-dots">
              {drawn && dots.map((dot) => (
                <DotMark
                  key={`${dot.kind} ${dot.members[0]!.id}`}
                  dot={dot}
                  perPx={perPx}
                  onPick={() => pick(dot)}
                  onFocus={() => tips.show([dot])}
                  onBlur={hideTip}
                />
              ))}
            </g>
          </svg>
          <div className="wm-pulses" aria-hidden="true">
            {drawn && dots.filter((dot) => dot.kind === 'live').map((dot) => (
              <Pulse key={dot.members[0]!.id} dot={dot} within={withMargin(drawn)} />
            ))}
          </div>
        </div>
        <div className="wm-status" hidden={!!world}>{error || t('worldmap.loading')}</div>
        <div className="wm-hint" hidden={!map.hint}>{t('worldmap.wheel_hint')}</div>
        <div className="wm-controls">
          <Control icon="plus" label={t('worldmap.zoom_in')} title={t('worldmap.zoom_in_key')} onClick={() => map.zoom(0.6)} />
          <Control icon="minus" label={t('worldmap.zoom_out')} title={t('worldmap.zoom_out_key')} onClick={() => map.zoom(1.6)} />
          <Control
            icon="compass"
            label={t('worldmap.show_all')}
            title={t('worldmap.show_all_key')}
            onClick={startOver}
          />
        </div>
      </div>
      <Legend points={points} />
    </div>
  );
}

/** The room the map takes, for a page that still waits for its dots. */
export const WorldMapSkeleton = () => (
  <div className="wm">
    <div className="wm-frame" />
    <ul className="legend wm-legend"><li>{'\u00a0'}</li></ul>
  </div>
);

const inNumbers = ({ x, y, w, h }: Area) => [x, y, w, h].map((n) => n.toFixed(2)).join(' ');

interface ControlProps { icon: IconName; label: string; title: string; onClick: () => void }

const Control = ({ icon, label, title, onClick }: ControlProps) => (
  <Button size="sm" className="wm-btn" aria-label={label} title={title} onClick={onClick}>
    <Icon name={icon} size={14} />
  </Button>
);

// ---------------------------------------------------------------- drawn

/** The countries. Nearly half a megabyte of outlines: drawn once, whatever moves on top of them. */
const Lands = memo(function Lands({ world, marked }: { world: World | null; marked: string }) {
  const hot = new Set(marked.split(','));
  return (
    <g className="wm-lands">
      {world?.countries.map(({ c: code, n: name, d: outline }) => (
        <path key={`${code} ${name}`} className={cn('wm-land', !!code && hot.has(code) && 'is-hot')} d={outline}>
          <title>{countryName(code, name)}</title>
        </path>
      ))}
    </g>
  );
});

function Route({ journey: [from, to], perPx }: { journey: Journey; perPx: number }) {
  return (
    <>
      <path className="wm-route" d={arcPath(from, to)} />
      <circle className="wm-route-end" cx={from[0]} cy={from[1]} r={4 * perPx} />
      <circle className="wm-route-end" cx={to[0]} cy={to[1]} r={4 * perPx} />
    </>
  );
}

interface DotMarkProps {
  dot: Dot;
  perPx: number;
  onPick: () => void;
  onFocus: () => void;
  onBlur: () => void;
}

/** One place, or the number of them that lie too close together to tell apart. */
function DotMark({ dot: { kind, spot: [x, y], weight, members }, perPx, onPick, onFocus, onBlur }: DotMarkProps) {
  const count = members.length, first = members[0]!.label;
  const label = count === 1 ? first : t('worldmap.places_near', { count, place: first });
  return (
    <g
      className={cn('wm-dot', KINDS[kind].className)}
      tabIndex={0}
      role="button"
      aria-label={`${KINDS[kind].label}: ${label}`}
      onFocus={onFocus}
      onBlur={onBlur}
      onClick={onPick}
      onKeyDown={(event) => {
        if (event.key !== 'Enter' && event.key !== ' ') return;
        event.preventDefault();
        onPick();
      }}
    >
      <circle className="wm-mark" cx={x} cy={y} r={radiusPx(weight) * perPx} />
      {count > 1 && <text className="wm-count" x={x} y={y} fontSize={10.5 * perPx} dy="0.35em">{count}</text>}
    </g>
  );
}

/** Somebody is playing there now. It is HTML above the SVG, moved by transform and opacity alone: anything animated inside
 *  the SVG makes the browser record the whole map again every frame. `within` is the area the stage covers. */
function Pulse({ dot: { spot: [x, y], weight }, within }: { dot: Dot; within: Area }) {
  const across = `${radiusPx(weight) * 1.9 * 2}px`;
  return (
    <span
      className="wm-pulse"
      style={{
        left: `${(((x - within.x) / within.w) * 100).toFixed(3)}%`,
        top: `${(((y - within.y) / within.h) * 100).toFixed(3)}%`,
        width: across,
        height: across,
      }}
    />
  );
}

function Legend({ points }: { points: MapPoint[] }) {
  const used = KIND_ORDER.filter((kind) => points.some((point) => point.kind === kind));
  return (
    <ul className="legend wm-legend">
      {used.map((kind) => (
        <li key={kind}>
          <span className={cn('wm-key', KINDS[kind].className)} />
          {KINDS[kind].label}
        </li>
      ))}
    </ul>
  );
}

// ---------------------------------------------------------------- what is under the pointer

/** A dot is under the pointer from this far outside it. */
const SLACK_PX = 2;

/** One tooltip for everything under the pointer, worked out from where the dots are rather than from which of two
 *  overlapping circles the browser says was entered: the same spot always says the same thing, and a dot under another
 *  (home, with somebody playing there) is never out of reach. The top one is first, and the tooltip stands by it. */
function useDotTips(dots: Dot[], perPx: number, map: ReturnType<typeof useMapView>) {
  const under = useRef('');   // which dots the tooltip is about

  // Drawn anew, the dots are elsewhere.
  useEffect(() => {
    under.current = '';
    hideTip();
    return hideTip;
  }, [map.drawn, dots]);

  function show(about: Dot[]) {
    const { spot, weight } = about[0]!;
    const at = map.onScreen(spot);
    if (!at) return;
    const r = radiusPx(weight);
    const mark = { left: at.x - r, top: at.y - r, bottom: at.y + r, width: r * 2 };
    const each = about.map((dot) => <DotTip key={dot.members[0]!.id} dot={dot} />);
    showTip(mark, each.length === 1 ? each[0] : <div className="wm-tips">{each}</div>);
  }

  function onPointerMove(event: PointerEvent) {
    const spot = map.spotAt(event);
    if (!spot) return hideTip();
    const covers = (dot: Dot) =>
      Math.hypot(dot.spot[0] - spot[0], dot.spot[1] - spot[1]) <= (radiusPx(dot.weight) + SLACK_PX) * perPx;
    const here = dots.filter(covers).reverse();
    const which = here.map((dot) => dots.indexOf(dot)).join();
    // Nothing new under the pointer, unless something else (a scroll hides every tooltip) took ours away meanwhile.
    if (which === under.current && (!here.length || tipShown())) return;
    under.current = which;
    if (here.length) show(here); else hideTip();
  }

  function onPointerLeave() {
    if (under.current) hideTip();
    under.current = '';
  }

  return { show, onPointerMove, onPointerLeave };
}

/** Of the places a dot stands for, this many are named. */
const NAMED = 6;

function DotTip({ dot: { members } }: { dot: Dot }) {
  if (members.length === 1) return <>{members[0]!.tip}</>;
  return (
    <div>
      <div className="fui-tooltip__title">{t('worldmap.places', { count: members.length })}</div>
      {members.slice(0, NAMED).map((member) => (
        <div key={member.id} className="fui-tooltip__row"><span>{member.label}</span></div>
      ))}
      <div className="fui-tooltip__title">{t('worldmap.click_to_zoom')}</div>
    </div>
  );
}

export interface PlaceTipProps {
  title: string;
  /** What stands in bold, and the words after it. */
  rows: ([value: string | number, words: string] | null | false | undefined)[];
}

export function PlaceTip({ title, rows }: PlaceTipProps) {
  return (
    <div>
      <div className="fui-tooltip__title">{title}</div>
      {rows.map((row, i) => row && (
        <div key={i} className="fui-tooltip__row">
          <strong>{typeof row[0] === 'number' ? num(row[0]) : row[0]}</strong>
          <span>{row[1]}</span>
        </div>
      ))}
    </div>
  );
}
