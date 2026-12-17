import { type KeyboardEvent, type ReactNode, useEffect, useRef, useState } from 'react';
import { hideTip, showTip } from '@/components/ui/tooltip';
import { cn } from '@/finui/cn';
import { duration } from '@/lib/format';
import { t } from '@/lib/i18n';
import { indexOfMax } from './format';
import { BAR, PEAK, Tip } from './tip';

export interface Bar {
  /** Under the bar. */
  label: string;
  /** Pointed at, and in the table. */
  title: string;
  seconds: number;
  note?: string | null;
  foot?: ReactNode;
}

export interface BarStripProps {
  bars: Bar[];
  /** What the chart shows, to a screen reader. */
  label: string;
  /** The heading of the bars in the table. */
  head: string;
  /** 3 labels every third bar, where there is no room for more. */
  labelEvery?: number;
  className: string;
}

/** Watch time as thin columns from one baseline. One tab stop: the arrows walk the columns and show what pointing at them
 *  does. Only the peak carries its value; a table for screen readers holds every one. */
export function BarStrip({ bars, label, head, labelEvery = 1, className }: BarStripProps) {
  const strip = useRef<HTMLDivElement>(null);
  const tracks = useRef<(HTMLDivElement | null)[]>([]);
  const [active, setActive] = useState(-1);
  const max = Math.max(0, ...bars.map((bar) => bar.seconds));
  const peak = indexOfMax(bars.map((bar) => bar.seconds));
  useEffect(() => hideTip, []);

  function pointAt(i: number) {
    setActive(i);
    const bar = bars[i];
    if (!bar) return hideTip();
    showTip(
      tracks.current[i]!.getBoundingClientRect(),
      <Tip title={bar.title} color={BAR} value={duration(bar.seconds)} note={bar.note} />,
    );
  }

  function onKeyDown(event: KeyboardEvent) {
    if (event.key === 'Escape') pointAt(-1);
    const step = { ArrowLeft: -1, ArrowRight: 1 }[event.key];
    if (!step) return;
    event.preventDefault();
    pointAt(active < 0 ? peak : Math.max(0, Math.min(bars.length - 1, active + step)));
  }

  return (
    <div
      ref={strip}
      className={cn('rc-bars', className)}
      tabIndex={max > 0 ? 0 : undefined}
      role="group"
      aria-label={t('pages.recap.bars_aria', { label })}
      onPointerLeave={() => document.activeElement !== strip.current && pointAt(-1)}
      onFocus={() => active < 0 && pointAt(peak)}
      onBlur={() => pointAt(-1)}
      onKeyDown={onKeyDown}
    >
      <div className="rc-cols" aria-hidden="true">
        {bars.map((bar, i) => (
          <div key={i} className={cn('rc-col', i === active && 'is-active')} onPointerEnter={() => pointAt(i)}>
            <div ref={(track) => { tracks.current[i] = track; }} className="rc-col-track">
              {i === peak && max > 0 && <span className="rc-col-peak mono">{duration(bar.seconds)}</span>}
              <span
                className="rc-bar"
                style={{ height: height(bar.seconds, max), background: i === peak && max > 0 ? PEAK : BAR }}
              />
            </div>
            <span className="rc-col-label mono">{i % labelEvery ? ' ' : bar.label}</span>
            {bar.foot}
          </div>
        ))}
      </div>
      <table className="sr-only">
        <caption>{label}</caption>
        <thead>
          <tr>
            <th>{head}</th>
            <th>{t('terms.watch_time')}</th>
          </tr>
        </thead>
        <tbody>
          {bars.map((bar, i) => (
            <tr key={i}>
              <td>{bar.title}</td>
              <td>{duration(bar.seconds)}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

/** The little there was can still be seen. */
const height = (seconds: number, max: number) => `${seconds > 0 ? Math.max(1.5, (seconds / max) * 100) : 0}%`;
