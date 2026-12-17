// What the charts with a horizontal axis share: they are as wide as their place, a band follows the pointer or the
// arrow keys from one place on the axis to the next, and the tooltip over it says what is there.

import { Fragment, type ReactNode, type RefObject, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { hideTip, showTip } from '@/components/ui/tooltip';
import { cn } from '@/finui/cn';
import { useLatest } from '@/lib/latest';

/** The drawing: its size, and where in it the plot stands, in px. */
export interface Box {
  width: number;
  height: number;
  left: number;
  right: number;
  top: number;
  bottom: number;
}

/** The width of an element, kept as it changes; 0 until it is known. */
export function useWidth(ref: RefObject<HTMLElement | null>): number {
  const [width, setWidth] = useState(0);
  useLayoutEffect(() => {
    if (!ref.current) return;
    const watch = new ResizeObserver(([entry]) => {
      const now = Math.floor(entry!.target.clientWidth);
      // A scroll bar coming and going must not set off drawings that bring it back.
      if (now > 0) setWidth((was) => (Math.abs(now - was) >= 2 ? now : was));
    });
    watch.observe(ref.current);
    return () => watch.disconnect();
  }, []);
  return width;
}

interface PlotProps {
  className?: string;
  label: string;
  height: number;
  margin: { left: number; right: number; top: number; bottom: number };
  /** How far up from the bottom the band and the pointer reach; the bottom margin, unless something below is read too. */
  reach?: number;
  /** How many places there are to read along the axis, and which one the keyboard starts at. */
  count: number;
  start: 'first' | 'last';
  /** Which place lies at a share of the plot's width. */
  placeAt: (share: number) => number;
  /** Where the band stands over a place. */
  bandAt: (place: number, box: Box) => { x: number; width: number };
  tip: (place: number) => ReactNode;
  /** The drawing. `band` goes where it belongs among the marks: behind columns, over a curve. */
  draw: (box: Box, band: ReactNode) => ReactNode;
  /** Under the plot: a legend. */
  children?: ReactNode;
}

export function Plot({
  className, label, height, margin, reach = margin.bottom, count, start, placeAt, bandAt, tip, draw, children,
}: PlotProps) {
  const chart = useRef<HTMLDivElement>(null), plot = useRef<HTMLDivElement>(null);
  const width = useWidth(chart);
  const [reading, setReading] = useState(-1);
  const box = { width, height, left: margin.left, right: width - margin.right, top: margin.top, bottom: height - margin.bottom };

  function read(place: number) {
    setReading(place);
    if (place < 0) { hideTip(); return; }
    const at = plot.current!.getBoundingClientRect();
    const band = bandAt(place, box);
    showTip({ left: at.left + band.x, width: band.width, top: at.top + box.top, bottom: at.bottom }, tip(place));
  }
  const within = (place: number) => Math.max(0, Math.min(count - 1, place));
  const opening = start === 'last' ? count - 1 : 0;

  // Another width, and the tooltip stands over the same place in the new drawing. Gone, it takes the tooltip with it.
  const now = useLatest({ reading, read });
  useEffect(() => { if (now.current.reading >= 0) now.current.read(now.current.reading); }, [width]);
  useEffect(() => () => { if (now.current.reading >= 0) hideTip(); }, []);

  const place = bandAt(Math.max(0, reading), box);
  const band = (
    <rect
      className="col-band"
      x={place.x}
      y={box.top}
      width={place.width}
      height={height - reach - box.top}
      rx={3}
      visibility={reading < 0 ? 'hidden' : 'visible'}
    />
  );

  return (
    <div
      ref={chart}
      className={cn('chart', className)}
      tabIndex={0}
      role="group"
      aria-label={label}
      onFocus={() => { if (reading < 0) read(opening); }}
      onBlur={() => read(-1)}
      onKeyDown={(event) => {
        if (event.key === 'Escape') read(-1);
        if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') return;
        event.preventDefault();
        read(reading < 0 ? opening : within(reading + (event.key === 'ArrowRight' ? 1 : -1)));
      }}
    >
      <div ref={plot} className="chart-plot">
        {width > 0 && (
          <svg width={width} height={height} viewBox={`0 0 ${width} ${height}`} aria-hidden="true">
            {draw(box, band)}
            <rect
              x={box.left}
              y={box.top}
              width={box.right - box.left}
              height={height - reach - box.top}
              fill="transparent"
              onPointerMove={(event) => {
                const at = event.currentTarget.getBoundingClientRect();
                read(within(placeAt((event.clientX - at.left) / at.width)));
              }}
              // The keyboard is reading it: the pointer passing by takes nothing away.
              onPointerLeave={() => { if (document.activeElement !== chart.current) read(-1); }}
            />
          </svg>
        )}
      </div>
      {children}
    </div>
  );
}

/** A chart with nothing in it: its name, and why it is empty. */
export function EmptyPlot({ className, label, children }: { className?: string; label: string; children: ReactNode }) {
  return (
    <div className={cn('chart', className)} role="group" aria-label={label}>
      <div className="fui-empty--chart">{children}</div>
    </div>
  );
}

interface LinesProps {
  box: Box;
  ticks: number[];
  /** Where a value stands, in px from the top. */
  y: (value: number) => number;
  write: (value: number) => string;
}

/** The lines across, with what each stands for on the left. */
export function Lines({ box, ticks, y, write }: LinesProps) {
  return ticks.map((tick) => {
    const at = Math.round(y(tick)) + 0.5;   // on the middle of a pixel, so the line is one pixel thick
    return (
      <Fragment key={tick}>
        <line x1={box.left} x2={box.right} y1={at} y2={at} className={tick === 0 ? 'axis-line' : 'grid-line'} />
        <text x={box.left - 8} y={at + 3.5} className="tick" textAnchor="end">{write(tick)}</text>
      </Fragment>
    );
  });
}
