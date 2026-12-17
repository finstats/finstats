// The wiring board for a Tautulli import: Plex users on the left, Jellyfin users on the right, and a wire from each Plex
// user to whoever they are now, like Among Us's Fix Wiring, for deciding whose history is whose. Drag a plug onto a
// socket, or pick a plug (a click, Enter) and then a socket; the arrow keys walk the sockets. A wire pulled out into
// nothing comes unplugged, and so does Delete on a plug. Several plugs may go into one socket, one plug into one socket
// only, and a Plex user left without a wire is not imported.

import {
  type CSSProperties,
  Fragment,
  type KeyboardEvent,
  type PointerEvent as ReactPointerEvent,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from 'react';
import { Avatar } from '@/components/media';
import { Button } from '@/components/ui/button';
import { Icon } from '@/components/ui/icon';
import { cn } from '@/finui/cn';
import { useListener } from '@/lib/hooks';
import { t } from '@/lib/i18n';

interface PlexUser {
  id: number;
  name: string;
  plays: number;
  first_at?: number | null;
  last_at?: number | null;
}
interface JellyfinUser {
  id: string;
  name: string;
  has_image?: boolean;
}
/** What an upload answers: who is in the backup, and who is here. */
export interface Board {
  plex_users: PlexUser[];
  jellyfin_users: JellyfinUser[];
}
export interface Wire {
  plex_user_id: number;
  jellyfin_user_id: string;
}

/** Plex user → Jellyfin user, in the order they were connected. */
type Wires = ReadonlyMap<number, string>;
type Point = [x: number, y: number];

const COLOURS = 8; // --wire-0 … --wire-7, the panel's wire colours
/** A press that moves further than this is a drag. */
const DRAG_PX = 4;

// The wires live outside the board, so one opened again after a look at another page keeps what was drawn on it. `key`
// says which upload they belong to.
let kept: { key: string; wires: Wires } | null = null;
const keyOf = ({ plex_users }: Board) => JSON.stringify(plex_users.map((user) => user.id));

/** What was drawn on this board before, to people who are still there. */
function keptWires(board: Board): Wires {
  if (kept?.key !== keyOf(board)) return new Map();
  return new Map([...kept.wires].filter(([, to]) => board.jellyfin_users.some((user) => user.id === to)));
}

interface WiringBoardProps {
  board: Board;
  /** What it fails with is said under the board. */
  onImport: (wires: Wire[]) => Promise<void>;
  /** Puts the board away. */
  onReset: () => void;
}

export function WiringBoard({ board, onImport, onReset }: WiringBoardProps) {
  const { plex_users: plexUsers, jellyfin_users: jellyfinUsers } = board;
  const [wires, setWires] = useState(() => keptWires(board));
  const [picking, setPicking] = useState<number | null>(null);
  const [snapped, setSnapped] = useState<string | null>(null);
  const [said, setSaid] = useState('');
  const [error, setError] = useState('');
  const [starting, setStarting] = useState(false);

  const root = useRef<HTMLDivElement>(null);
  const layer = useRef<SVGSVGElement>(null);
  const plugs = useRef(new Map<number, HTMLButtonElement>());
  const sockets = useRef(new Map<string, HTMLButtonElement>());
  useEffect(() => {
    kept = { key: keyOf(board), wires };
  }, [wires]);

  const plexName = (id: number) => plexUsers.find((user) => user.id === id)?.name;
  const jellyfinName = (id: string | undefined) => jellyfinUsers.find((user) => user.id === id)?.name;
  const colourOf = (plex: number) => `var(--wire-${plexUsers.findIndex((user) => user.id === plex) % COLOURS})`;

  // ---- wiring
  function connect(plex: number, jellyfin: string) {
    setWires((was) => new Map([...was].filter(([id]) => id !== plex)).set(plex, jellyfin));
    setSnapped(jellyfin);
    setSaid(t('settings.wiring.said_connected', { plex: plexName(plex), jellyfin: jellyfinName(jellyfin) }));
    setPicking(null);
  }
  function unplug(plex: number) {
    if (!wires.has(plex)) return;
    setWires(new Map([...wires].filter(([id]) => id !== plex)));
    setSaid(t('settings.wiring.said_unplugged', { name: plexName(plex) }));
  }

  // ---- by click and by keyboard: a plug is picked, and then a socket
  function pick(plex: number) {
    if (picking === plex) return stopPicking();
    setPicking(plex);
    setSaid(t('settings.wiring.said_choose', { name: plexName(plex) }));
    sockets.current.get(wires.get(plex) ?? jellyfinUsers[0]?.id ?? '')?.focus();
  }
  /** Nothing was chosen: back to the plug. */
  function stopPicking() {
    if (picking === null) return;
    plugs.current.get(picking)?.focus();
    setPicking(null);
  }
  function choose(jellyfin: string) {
    if (picking === null) return;
    plugs.current.get(picking)?.focus();
    connect(picking, jellyfin);
  }
  function walk(from: string, by: number) {
    const at = jellyfinUsers.findIndex((user) => user.id === from);
    sockets.current.get(jellyfinUsers[(at + by + jellyfinUsers.length) % jellyfinUsers.length]!.id)?.focus();
  }
  // Picking ends with a press anywhere off the board.
  useListener(document, 'pointerdown', (e) => {
    if (!root.current?.contains(e.target as Node)) setPicking(null);
  });

  function onEscape(e: KeyboardEvent) {
    if (e.key !== 'Escape' || picking === null) return;
    e.preventDefault();
    e.stopPropagation();
    stopPicking();
  }
  function onPlugKey(e: KeyboardEvent, plex: number) {
    onEscape(e);
    if ((e.key !== 'Delete' && e.key !== 'Backspace') || !wires.has(plex)) return;
    e.preventDefault();
    unplug(plex);
  }
  function onSocketKey(e: KeyboardEvent, jellyfin: string) {
    onEscape(e);
    if (picking === null || (e.key !== 'ArrowDown' && e.key !== 'ArrowUp')) return;
    e.preventDefault();
    walk(jellyfin, e.key === 'ArrowDown' ? 1 : -1);
  }

  // ---- by dragging: the wire lands in the socket under the pointer, or in nothing, and comes out
  const { drag, endsDrag, handlers } = useDrag({
    onStart: () => setPicking(null),
    onDrop(plex, [x, y]) {
      const under = document.elementFromPoint(x, y);
      const socket = [...sockets.current].find(([, button]) => button.contains(under));
      if (socket) connect(plex, socket[0]);
      else unplug(plex);
    },
    onCancel: unplug,
  });

  const cables = useCables({ wires, drag, plugs, sockets, layer });

  async function start() {
    setError('');
    setStarting(true);
    try {
      await onImport([...wires].map(([plex, jellyfin]) => ({ plex_user_id: plex, jellyfin_user_id: jellyfin })));
      kept = null; // imported: a new upload starts a new board
    } catch (e) {
      setError((e as Error).message);
      setStarting(false);
    }
  }

  const plays = plexUsers.reduce((sum, user) => sum + (wires.has(user.id) ? user.plays || 0 : 0), 0);
  const summary = [
    t('settings.wiring.summary_users', { wired: wires.size, count: plexUsers.length }),
    t('settings.wiring.summary_plays', { count: plays }),
    wires.size > 0 && wires.size < plexUsers.length && t('settings.wiring.summary_rest'),
  ];

  return (
    <div className="wire-wrap">
      <p className="fui-field__help">{t('settings.wiring.help')}</p>
      <div
        ref={root}
        className={cn('wire-board', picking !== null && 'is-picking')}
        role="group"
        aria-label={t('settings.wiring.board_aria')}
      >
        <div className="wire-head">
          <span>
            <Icon name="play" size={13} />
            Plex
          </span>
          <span>Jellyfin</span>
        </div>
        <div className="wire-panel">
          <ul className="wire-col" aria-label={t('settings.wiring.plex_users')}>
            {plexUsers.map((user) => {
              const { id, name, plays: count } = user;
              const to = jellyfinName(wires.get(id));
              return (
                <li key={id} className={cn('wire-row', !count && 'is-empty')}>
                  <span className="wire-who">
                    <span className="wire-name">{name}</span>
                    <span className="wire-meta">{metaOf(user)}</span>
                  </span>
                  <button
                    ref={keep(plugs.current, id)}
                    type="button"
                    className={cn('wire-plug', to && 'is-wired', picking === id && 'is-picking')}
                    data-plex={id}
                    style={{ '--wire': colourOf(id) } as CSSProperties}
                    aria-pressed={!!to}
                    aria-label={
                      to
                        ? t('settings.wiring.plug_connected', { name, count, to })
                        : t('settings.wiring.plug_free', { name, count })
                    }
                    onClick={() => {
                      if (!endsDrag()) pick(id);
                    }}
                    onKeyDown={(e) => onPlugKey(e, id)}
                    {...handlers(id)}
                  >
                    <span className="wire-nub" />
                  </button>
                </li>
              );
            })}
          </ul>
          <svg ref={layer} className="wire-layer" aria-hidden="true">
            {cables.map(({ plex, d, live }) => (
              <Fragment key={plex}>
                <path className="wire-edge" d={d} />
                <path className={cn('wire', live && 'is-live')} d={d} style={{ stroke: colourOf(plex) }} />
              </Fragment>
            ))}
          </svg>
          <ul className="wire-col" aria-label={t('settings.wiring.jellyfin_users')}>
            {jellyfinUsers.map(({ id, name, has_image }) => {
              const into = [...wires].filter(([, to]) => to === id);
              return (
                <li key={id} className="wire-row">
                  <button
                    ref={keep(sockets.current, id)}
                    type="button"
                    className={cn('wire-socket', into.length > 0 && 'is-wired', snapped === id && 'is-snapped')}
                    data-jf={id}
                    // The colour of the wire in it, or of the first of them.
                    style={into[0] && ({ '--wire': colourOf(into[0][0]) } as CSSProperties)}
                    aria-label={socketWords(name, into.length, picking === null ? undefined : plexName(picking))}
                    onClick={() => choose(id)}
                    onKeyDown={(e) => onSocketKey(e, id)}
                    onAnimationEnd={() => setSnapped(null)}
                  >
                    <span className="wire-hole" />
                  </button>
                  <Avatar id={id} name={name} size={24} hasImage={has_image} />
                  <span className="wire-name">{name}</span>
                </li>
              );
            })}
          </ul>
        </div>
      </div>
      <p className="sr-only" aria-live="polite">
        {said}
      </p>
      <p className="wire-summary">{summary.filter(Boolean).join(' · ')}</p>
      <p className="wire-error" role="alert">
        {error}
      </p>
      <div className="wire-actions">
        <Button className="wire-reset" onClick={onReset}>
          {t('settings.wiring.start_over')}
        </Button>
        <Button variant="primary" className="wire-import" disabled={!wires.size || starting} onClick={start}>
          {wires.size ? t('settings.wiring.import_plays', { count: plays }) : t('settings.wiring.import')}
        </Button>
      </div>
    </div>
  );
}

/** Keeps a row's button by whose it is. */
const keep =
  <Id,>(buttons: Map<Id, HTMLButtonElement>, id: Id) =>
  (button: HTMLButtonElement | null) => {
    if (button) buttons.set(id, button);
    else buttons.delete(id);
  };

/** "214 plays · 2024 – 2025". */
function metaOf({ plays, first_at, last_at }: PlexUser): string {
  if (!plays) return t('settings.wiring.no_plays');
  const years = [first_at, last_at || first_at].flatMap((at) => (at ? [new Date(at * 1000).getFullYear()] : []));
  return [t('terms.play', { count: plays }), [...new Set(years)].join(' – ')].filter(Boolean).join(' · ');
}

function socketWords(name: string, wired: number, picking: string | undefined): string {
  if (picking !== undefined) return t('settings.wiring.socket_pick', { plex: picking, jellyfin: name });
  return wired ? t('settings.wiring.socket_wired', { name, count: wired }) : t('settings.wiring.socket', { name });
}

// ---------------------------------------------------------------- dragging

interface Drag {
  plex: number;
  at: Point;
}
interface DragEvents {
  /** The press became a drag. */
  onStart: () => void;
  onDrop: (plex: number, at: Point) => void;
  /** The browser took the pointer away. */
  onCancel: (plex: number) => void;
}

/** A plug pulled by the pointer: the window's coordinates it is at, and what to give each plug. */
function useDrag({ onStart, onDrop, onCancel }: DragEvents) {
  const [drag, setDrag] = useState<Drag | null>(null);
  const pressed = useRef<{ plex: number; from: Point; moved: boolean } | null>(null);
  const swallow = useRef(false);

  function onPointerDown(e: ReactPointerEvent, plex: number) {
    if (e.button !== 0) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    pressed.current = { plex, from: [e.clientX, e.clientY], moved: false };
  }
  function onPointerMove(e: ReactPointerEvent) {
    const it = pressed.current;
    if (!it) return;
    if (!it.moved) {
      if (Math.hypot(e.clientX - it.from[0], e.clientY - it.from[1]) <= DRAG_PX) return;
      it.moved = true;
      onStart();
    }
    setDrag({ plex: it.plex, at: [e.clientX, e.clientY] });
  }
  function end(act: (plex: number) => void) {
    const it = pressed.current;
    pressed.current = null;
    if (!it?.moved) return;
    setDrag(null);
    // The click a drag ends with is not a pick. That one alone: where none comes, the timer takes the wait for it back.
    swallow.current = true;
    setTimeout(() => {
      swallow.current = false;
    }, 0);
    act(it.plex);
  }

  /** Is this click the one a drag ends with? */
  function endsDrag() {
    const was = swallow.current;
    swallow.current = false;
    return was;
  }

  return {
    drag,
    endsDrag,
    handlers: (plex: number) => ({
      onPointerDown: (e: ReactPointerEvent) => onPointerDown(e, plex),
      onPointerMove,
      onPointerUp: (e: ReactPointerEvent) => end((id) => onDrop(id, [e.clientX, e.clientY])),
      onPointerCancel: () => end(onCancel),
    }),
  };
}

// ---------------------------------------------------------------- the cables

interface Cable {
  plex: number;
  /** Its path. */
  d: string;
  /** It follows the pointer. */
  live: boolean;
}

interface CableParts {
  wires: Wires;
  drag: Drag | null;
  plugs: { current: Map<number, HTMLButtonElement> };
  sockets: { current: Map<string, HTMLButtonElement> };
  /** What they are drawn on. */
  layer: { current: SVGSVGElement | null };
}

/** A curve from each plug to its socket, measured from where they lie, and again whenever the board changes size. */
function useCables({ wires, drag, plugs, sockets, layer }: CableParts): Cable[] {
  const [cables, setCables] = useState<Cable[]>([]);

  function measure() {
    const panel = layer.current!.getBoundingClientRect();
    const inPanel = ([x, y]: Point): Point => [x - panel.left, y - panel.top];
    const laid = [...wires].flatMap(([plex, to]): Cable[] => {
      const plug = plugs.current.get(plex),
        socket = sockets.current.get(to);
      if (!plug || !socket || drag?.plex === plex) return [];
      return [{ plex, d: curve(inPanel(middle(plug)), inPanel(middle(socket))), live: false }];
    });
    const pulled = drag && plugs.current.get(drag.plex);
    if (pulled) laid.push({ plex: drag.plex, d: curve(inPanel(middle(pulled)), inPanel(drag.at)), live: true });
    setCables((was) => (JSON.stringify(was) === JSON.stringify(laid) ? was : laid));
  }

  useLayoutEffect(measure, [wires, drag]);
  useLayoutEffect(() => {
    const watch = new ResizeObserver(measure);
    watch.observe(layer.current!);
    return () => watch.disconnect();
  }, [wires, drag]);
  return cables;
}

/** The middle of the nub of a plug, or of the hole of a socket. */
function middle(button: HTMLElement): Point {
  const { left, top, width, height } = (button.firstElementChild ?? button).getBoundingClientRect();
  return [left + width / 2, top + height / 2];
}

function curve([x1, y1]: Point, [x2, y2]: Point): string {
  const bend = Math.max(30, Math.abs(x2 - x1) * 0.45);
  return `M ${x1} ${y1} C ${x1 + bend} ${y1}, ${x2 - bend} ${y2}, ${x2} ${y2}`;
}
