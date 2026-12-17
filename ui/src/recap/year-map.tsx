import { type KeyboardEvent, useEffect, useMemo, useRef, useState } from 'react';
import { hideTip, showTip } from '@/components/ui/tooltip';
import { cn } from '@/finui/cn';
import { duration } from '@/lib/format';
import { t } from '@/lib/i18n';
import { daysOf, isoDay, longDay, monthShort, weekday, WEEKDAYS_SHORT } from './format';
import { Tip } from './tip';
import type { Recap } from './types';

/** One hue, quiet to busy (app.css). */
const HEAT = [0, 1, 2, 3, 4].map((level) => `var(--rc-heat-${level})`);

interface Cell {
  day: string;
  seconds: number;
  plays: number;
  /** From 0, a week each; the row is the day of the week, from Monday. */
  column: number;
  row: number;
  color: string;
}
interface MonthLabel { month: string; column: number }

/** The period's days, a week to a column, and the months over the first full week of each. */
function calendarOf(recap: Recap): { cells: Cell[]; months: MonthLabel[]; columns: number } {
  const played = new Map(recap.days.map((day) => [day.date, day]));
  const level = levels(recap.days.map((day) => day.watch_s));
  const cells: Cell[] = [], months: MonthLabel[] = [];
  let column = 0;
  for (const date of daysOf(recap.months)) {
    const row = weekday(date), day = isoDay(date);
    if (row === 0 && cells.length) column += 1;
    if (date.getDate() === 1) {
      const at = row === 0 ? column : column + 1, before = months[months.length - 1];
      if (!before || at - before.column >= 3) months.push({ month: monthShort(date), column: at });
    }
    const { watch_s: seconds = 0, plays = 0 } = played.get(day) ?? {};
    cells.push({ day, seconds, plays, column, row, color: HEAT[level(seconds)]! });
  }
  return { cells, months, columns: column + 1 };
}

/** Which of the colours a day wears. The steps follow the 95th percentile, so a single marathon day does not wash the rest
 *  of the year out. */
function levels(days: number[]) {
  const busy = days.filter((seconds) => seconds > 0).sort((a, b) => a - b);
  const top = busy[Math.min(busy.length - 1, Math.floor(busy.length * 0.95))] ?? 0;
  return (seconds: number) => (seconds > 0 && top > 0 ? 1 + Math.min(3, Math.floor(Math.min(1, seconds / top) * 4)) : 0);
}

const ARROWS: Record<string, [column: number, row: number]> = {
  ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1],
};

/** Every day of the period as one cell, a week to a column. The arrows move a week sideways, a day up and down. */
export function YearMap({ recap }: { recap: Recap }) {
  const { cells, months, columns } = useMemo(() => calendarOf(recap), [recap]);
  const map = useRef<HTMLDivElement>(null);
  const grid = useRef<HTMLDivElement>(null);
  const [active, setActive] = useState(-1);
  const [said, setSaid] = useState('');
  useEffect(() => hideTip, []);

  const today = isoDay(new Date());
  const track = { gridTemplateColumns: `repeat(${columns}, minmax(0, 1fr))` };

  function pointAt(i: number) {
    setActive(i);
    const cell = cells[i];
    if (!cell) return hideTip();
    const rested = cell.seconds <= 0;
    showTip(grid.current!.children[i]!.getBoundingClientRect(), (
      <Tip
        title={longDay(cell.day)}
        color={rested ? HEAT[1]! : cell.color}
        value={rested ? undefined : duration(cell.seconds)}
        note={rested ? t('pages.recap.nothing_played') : t('terms.play', { count: cell.plays })}
      />
    ));
  }

  function onKeyDown(event: KeyboardEvent) {
    if (event.key === 'Escape') return pointAt(-1);
    const move = ARROWS[event.key];
    if (!move) return;
    event.preventDefault();
    const from = cells[Math.max(0, active)]!;
    const next = cells.findIndex((cell) => cell.column === from.column + move[0] && cell.row === from.row + move[1]);
    if (next < 0) return;
    pointAt(next);
    grid.current!.children[next]!.scrollIntoView({ block: 'nearest', inline: 'nearest' });
    setSaid(sayDay(cells[next]!));
  }

  return (
    <div
      ref={map}
      className="rc-heat"
      tabIndex={0}
      role="group"
      aria-label={t('pages.recap.heat_aria', { count: recap.days.filter((day) => day.watch_s > 0).length })}
      onPointerLeave={() => document.activeElement !== map.current && pointAt(-1)}
      onFocus={() => active < 0 && pointAt(Math.max(0, cells.findIndex((cell) => cell.seconds > 0)))}
      onBlur={() => pointAt(-1)}
      onKeyDown={onKeyDown}
    >
      <div className="rc-heat-scroll">
        <div className="rc-heat-body" style={{ minWidth: columns * 13 + 34 }}>
          <div className="rc-heat-months" style={track} aria-hidden="true">
            {months.map(({ month, column }) => (
              <span key={column} className="rc-heat-month mono" style={{ gridColumn: String(column + 1) }}>{month}</span>
            ))}
          </div>
          <div className="rc-heat-rows">
            <div className="rc-heat-dow mono" aria-hidden="true">
              {/* Monday, Wednesday and Friday: there is no room for more. */}
              {WEEKDAYS_SHORT.map((name, i) => <span key={i}>{i % 2 || i > 4 ? '' : name}</span>)}
            </div>
            <div ref={grid} className="rc-heat-grid" style={track} aria-hidden="true">
              {cells.map((cell, i) => (
                <span
                  key={cell.day}
                  className={cn('rc-heat-cell', cell.day > today && 'is-future', i === active && 'is-active')}
                  style={{ gridColumn: String(cell.column + 1), gridRow: String(cell.row + 1), background: cell.color }}
                  onPointerEnter={() => pointAt(i)}
                />
              ))}
            </div>
          </div>
        </div>
      </div>
      <div className="rc-heat-legend mono" aria-hidden="true">
        <span>{t('pages.recap.less')}</span>
        {HEAT.map((color) => <i key={color} style={{ background: color }} />)}
        <span>{t('pages.recap.more')}</span>
      </div>
      <p className="sr-only" aria-live="polite">{said}</p>
    </div>
  );
}

const sayDay = ({ day, seconds, plays }: Cell) =>
  (seconds > 0
    ? t('pages.recap.heat_live', { day: longDay(day), time: duration(seconds), plays: t('terms.play', { count: plays }) })
    : t('pages.recap.heat_live_none', { day: longDay(day) }));
