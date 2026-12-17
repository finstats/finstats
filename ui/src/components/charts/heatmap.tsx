import { Fragment, useEffect, useRef, useState } from 'react';
import { hideTip, showTip } from '@/components/ui/tooltip';
import { play } from '@/finmotion/motion';
import { cn } from '@/finui/cn';
import { duration } from '@/lib/format';
import { lang, t } from '@/lib/i18n';
import { useMove, useSame } from '@/lib/morph';
import type { HeatmapData } from '@/lib/types';
import { EmptyPlot, useWidth } from './plot';
import { counted, type Metric } from './scale';

const NOTHING = 'var(--heat-0)';
const RAMP = ['var(--heat-1)', 'var(--heat-2)', 'var(--heat-3)', 'var(--heat-4)', 'var(--heat-5)', 'var(--heat-6)'];
const colorOf = (share: number) => (share <= 0 ? NOTHING : RAMP[Math.min(RAMP.length - 1, Math.floor(share * RAMP.length - 1e-9))]);

// Monday first, as the rows come; 1 January 2024 was a Monday.
const weekdays = (weekday: 'short' | 'long') => {
  const format = new Intl.DateTimeFormat(lang(), { weekday });
  return Array.from({ length: 7 }, (_, i) => format.format(new Date(2024, 0, 1 + i)));
};
export const DAYS = weekdays('short');
const DAYS_LONG = weekdays('long').map((day) => day.charAt(0).toLocaleUpperCase(lang()) + day.slice(1));
export const HOURS = Array.from({ length: 24 }, (_, hour) => hour);
export const two = (hour: number) => String(hour).padStart(2, '0');

/** Where the cells stand, in px. */
const LEFT = 34, TOP = 4, BOTTOM = 20, GAP = 2, CELL = 20;
const HEIGHT = TOP + 7 * CELL + 6 * GAP + BOTTOM;

type Cell = { day: number; hour: number };
const MOVES: Record<string, [days: number, hours: number]> = {
  ArrowLeft: [0, -1],
  ArrowRight: [0, 1],
  ArrowUp: [-1, 0],
  ArrowDown: [1, 0],
};

export interface HeatmapProps {
  data: HeatmapData | null | undefined;
  metric?: Metric;
}

/** When in the week things are watched: an hour a cell, darker the more there was. */
export function Heatmap({ data, metric = 'plays' }: HeatmapProps) {
  const max = Math.max(0, ...(data?.[metric] ?? []).flat());
  if (!data || max <= 0) return <EmptyPlot className="heat" label={t('charts.heat_aria')}>{t('plays_table.empty_range')}</EmptyPlot>;
  return <Cells data={data} grid={data[metric]!} max={max} />;
}

interface CellsProps {
  data: HeatmapData;
  /** The figures that colour the cells, and the highest of them. */
  grid: number[][];
  max: number;
}

function Cells({ data, grid, max }: CellsProps) {
  const chart = useRef<HTMLDivElement>(null), drawing = useRef<SVGSVGElement>(null);
  const width = useWidth(chart);
  const [reading, setReading] = useState<Cell | null>(null);
  useEffect(() => hideTip, []);

  // Each hour goes from the colour it had: the same hours stand in the same places whatever the range.
  const cells = useRef<(SVGRectElement | null)[]>([]);
  const colors = useSame(DAYS.flatMap((_, day) => HOURS.map((hour) => colorOf((grid[day]?.[hour] || 0) / max))));
  useMove(colors, (before) => {
    cells.current.forEach((cell, i) => {
      if (cell && before[i] !== colors[i]) play(cell, [{ fill: before[i] }, { fill: colors[i] }], 'glide', { fill: 'none' });
    });
  });

  const cellWidth = (width - LEFT - GAP * 23) / 24;
  const x = (hour: number) => LEFT + hour * (cellWidth + GAP);
  const y = (day: number) => TOP + day * (CELL + GAP);

  function read(cell: Cell | null) {
    setReading(cell);
    if (!cell) { hideTip(); return; }
    const at = drawing.current!.getBoundingClientRect();
    const left = at.left + x(cell.hour), top = at.top + y(cell.day);
    showTip({ left, top, width: cellWidth, bottom: top + CELL }, <CellTip data={data} {...cell} />);
  }

  return (
    <div
      ref={chart}
      className="chart heat"
      tabIndex={0}
      role="group"
      aria-label={t('charts.heat_aria')}
      onFocus={() => { if (!reading) read({ day: 0, hour: 0 }); }}
      onBlur={() => read(null)}
      onKeyDown={(event) => {
        if (event.key === 'Escape') read(null);
        const move = MOVES[event.key];
        if (!move) return;
        event.preventDefault();
        const { day, hour } = reading ?? { day: 0, hour: 0 };
        read({ day: Math.max(0, Math.min(6, day + move[0])), hour: Math.max(0, Math.min(23, hour + move[1])) });
      }}
    >
      <div className="chart-plot">
        {width > 0 && (
          <svg
            ref={drawing}
            width={width}
            height={HEIGHT}
            viewBox={`0 0 ${width} ${HEIGHT}`}
            aria-hidden="true"
            // The keyboard is reading it: the pointer passing by takes nothing away.
            onPointerLeave={() => { if (document.activeElement !== chart.current) read(null); }}
          >
            {DAYS.map((name, day) => (
              <Fragment key={day}>
                <text x={0} y={y(day) + CELL / 2 + 3.5} className="tick">{name}</text>
                {HOURS.map((hour) => (
                  <rect
                    key={hour}
                    ref={(cell) => { cells.current[day * 24 + hour] = cell; }}
                    className={cn('heat-cell', reading?.day === day && reading.hour === hour && 'is-active')}
                    x={x(hour)}
                    y={y(day)}
                    width={Math.max(1, cellWidth)}
                    height={CELL}
                    rx={3}
                    style={{ fill: colors[day * 24 + hour] }}
                    onPointerEnter={() => read({ day, hour })}
                  />
                ))}
              </Fragment>
            ))}
            {HOURS.filter((hour) => hour % 3 === 0).map((hour) => (
              <text key={hour} x={x(hour) + cellWidth / 2} y={HEIGHT - 5} className="tick" textAnchor="middle">{two(hour)}</text>
            ))}
          </svg>
        )}
      </div>
      <div className="heat-scale">
        <span>{t('charts.less')}</span>
        {[NOTHING, ...RAMP].map((color) => <span key={color} className="heat-swatch" style={{ background: color }} />)}
        <span>{t('charts.more')}</span>
      </div>
    </div>
  );
}

function CellTip({ data, day, hour }: Cell & { data: HeatmapData }) {
  const [plays, playsWords] = counted('terms.play', data.plays?.[day]?.[hour] || 0);
  return (
    <div>
      <div className="fui-tooltip__title">{`${DAYS_LONG[day]} ${two(hour)}:00–${two((hour + 1) % 24)}:00`}</div>
      <div className="fui-tooltip__row">
        <strong>{plays}</strong>
        <span>{playsWords}</span>
      </div>
      <div className="fui-tooltip__row">
        <strong>{duration(data.watch_s?.[day]?.[hour])}</strong>
        <span>{t('charts.watched')}</span>
      </div>
    </div>
  );
}
