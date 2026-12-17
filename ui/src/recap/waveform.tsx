import { useEffect } from 'react';
import { hideTip, showTip } from '@/components/ui/tooltip';
import { cn } from '@/finui/cn';
import { duration } from '@/lib/format';
import { t, tNode } from '@/lib/i18n';
import { dayRange, daysOf, indexOfMax, isoDay, monthShort, weekday } from './format';
import { BAR, PEAK, Tip } from './tip';
import type { Recap } from './types';

interface Week {
  from: Date;
  to: Date;
  seconds: number;
  /** The month that begins in it. */
  month?: string;
}

/** The period cut into Monday-to-Sunday weeks. */
function weeksOf(recap: Recap): Week[] {
  const watched = new Map(recap.days.map((day) => [day.date, day.watch_s]));
  const weeks: Week[] = [];
  for (const day of daysOf(recap.months)) {
    if (!weeks.length || weekday(day) === 0) weeks.push({ from: day, to: day, seconds: 0 });
    const week = weeks[weeks.length - 1]!;
    if (day.getDate() === 1) week.month = monthShort(day);
    week.to = day;
    week.seconds += watched.get(isoDay(day)) ?? 0;
  }
  return weeks;
}

const datesOf = (week: Week) => dayRange(isoDay(week.from), isoDay(week.to));

/** The year as sound: one bar a week, mirrored around the middle like a waveform. The loudest week is lit. Decoration with
 *  a caption: the calendar further down is the version that can be read day by day. */
export function Waveform({ recap }: { recap: Recap }) {
  useEffect(() => hideTip, []);
  const weeks = weeksOf(recap);
  const max = Math.max(0, ...weeks.map((week) => week.seconds));
  if (!max) return null;

  const peak = indexOfMax(weeks.map((week) => week.seconds));
  const columns = { gridTemplateColumns: `repeat(${weeks.length}, minmax(0, 1fr))` };
  return (
    <figure className="rc-wave-wrap">
      <div className="rc-wave" style={columns} aria-hidden="true" onPointerLeave={hideTip}>
        {weeks.map((week, i) => (
          <span
            key={i}
            className="rc-wave-slot"
            onPointerEnter={(event) => {
              showTip(event.currentTarget.getBoundingClientRect(), <WeekTip week={week} lit={i === peak} />);
            }}
          >
            <span
              className={cn('rc-wave-bar', i === peak && 'is-peak', !week.seconds && 'is-silent')}
              style={{ height: week.seconds ? `${Math.max(4, (week.seconds / max) * 100)}%` : '0%', '--i': i }}
            />
          </span>
        ))}
      </div>
      <div className="rc-wave-months" style={columns} aria-hidden="true">
        {monthLabels(weeks).map(({ month, at }) => (
          <span key={at} className="mono" style={{ gridColumn: String(at + 1) }}>{month}</span>
        ))}
      </div>
      <figcaption className="rc-note">
        {tNode('pages.recap.wave_caption', { week: <strong>{datesOf(weeks[peak]!)}</strong>, time: duration(max) })}
      </figcaption>
    </figure>
  );
}

function WeekTip({ week, lit }: { week: Week; lit: boolean }) {
  const { seconds } = week;
  const said = seconds ? { value: duration(seconds) } : { note: t('pages.recap.nothing_played') };
  return <Tip title={datesOf(week)} color={lit ? PEAK : BAR} {...said} />;
}

/** A month is named over the week it begins in, unless the name before it stands too near. */
function monthLabels(weeks: Week[]) {
  const labels: { month: string; at: number }[] = [];
  weeks.forEach(({ month }, at) => {
    const before = labels[labels.length - 1];
    if (month && (!before || at - before.at >= 3)) labels.push({ month, at });
  });
  return labels;
}
