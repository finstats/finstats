import { Fragment, type ReactNode, useId, useMemo } from 'react';
import { clamp, useMorph } from '@/lib/morph';
import type { Box } from './charts/plot';
import { type ColumnData, columnsWay, laidOut } from './columns.plan';

export interface ColumnsProps {
  /** The same object while it is the same data (`useMemo`, `useSame`): other data is moved to. */
  data: ColumnData;
  box: Box;
  /** What lies behind the columns: the band over the one being read. */
  children?: ReactNode;
}

/** The columns themselves, as every column chart draws them inside its <svg>: the lines behind them, the stacks, a label
 *  under every so many. Given other data they move there (columns.plan.ts). */
export function Columns({ data, box, children }: ColumnsProps) {
  const clip = `columns-${useId()}`;
  const target = useMemo(() => laidOut(data, box), [data, box.width]);
  const { bars, ticks, labels } = useMorph(target, columnsWay);

  return (
    <>
      {/* A column on its way in or out of the range does not cross the scale. */}
      <defs>
        <clipPath id={clip}>
          <rect x={box.left} y={0} width={box.right - box.left} height={box.height} />
        </clipPath>
      </defs>
      <g>
        {[...ticks].map(([key, { value, text, y, fade }]) => (
          <Fragment key={key}>
            <line
              className={value === 0 ? 'axis-line' : 'grid-line'}
              x1={box.left}
              x2={box.right}
              y1={y}
              y2={y}
              opacity={seen(fade)}
            />
            <text x={box.left - 8} y={y + 3.5} className="tick" textAnchor="end" opacity={seen(fade)}>{text}</text>
          </Fragment>
        ))}
        {[...labels].map(([key, { text, x, fade }]) => (
          <text
            key={key}
            className="tick"
            x={x}
            y={box.height - 6}
            textAnchor="middle"
            // One on its way past the axis is gone by the time it would stand beside the chart.
            opacity={seen(fade * clamp((x - box.left + 16) / 16))}
          >
            {text}
          </text>
        ))}
      </g>
      <g>{children}</g>
      <g clipPath={`url(#${clip})`}>
        {[...bars].map(([key, { x, width, fade, pieces }]) => pieces.map((piece) => (
          <path
            key={`${key} ${piece.key}`}
            style={{ fill: piece.color }}
            opacity={seen(fade)}
            d={outline(x - width / 2, width, piece.foot, piece.head, Math.min(piece.round, width / 2))}
          />
        )))}
      </g>
    </>
  );
}

const seen = (fade: number) => (fade < 1 ? Math.max(0, fade) : undefined);

/** A part of a column, its upper corners rounded by `r`. */
function outline(x: number, width: number, foot: number, head: number, r: number): string {
  if (r <= 0.01) return `M${x},${foot} V${head} H${x + width} V${foot} Z`;
  const right = x + width;
  return `M${x},${foot} V${head + r} Q${x},${head} ${x + r},${head} H${right - r} Q${right},${head} ${right},${head + r} V${foot} Z`;
}
