import { hoursOf, indexOfMax, longDay, monthName, monthOf, monthShort } from '@/recap/format';
import { Accent, Art, Big, Eyebrow, Line, Slide, Words } from '@/recap/stage';
import { useYear } from '@/recap/year';
import { cn } from '@/finui/cn';
import { clockTime, duration, num } from '@/lib/format';
import { t, tNode } from '@/lib/i18n';

/** The biggest month, hour and day. */
export function MonthScene() {
  const { recap: { months, hours, records }, voice } = useYear();
  // Picked by the seconds, as the page's own chapter does: hours are rounded only where they are written.
  const seconds = months.map((month) => month.watch_s), peak = indexOfMax(seconds);
  const month = <Accent>{monthName(monthOf(months[peak]!.month))}</Accent>;
  const hour = <strong>{clockTime(new Date(2024, 0, 1, indexOfMax(hours)))}</strong>;
  const biggest = records.biggest_day;
  return (
    <Slide className="st-split">
      <Art>
        <Months names={months.map((month) => monthShort(monthOf(month.month)))} seconds={seconds} peak={peak} />
      </Art>
      <Words>
        <Eyebrow>{t(`pages.recap.play.month_eyebrow.${voice.form}`, { name: voice.who })}</Eyebrow>
        <Big>{tNode('pages.recap.play.month_title', { month })}</Big>
        <Line>
          {hours.some((each) => each > 0) && <>
            {tNode('pages.recap.play.month_hour', { hour })}
            {' '}
          </>}
          {biggest && tNode('pages.recap.play.month_day', {
            day: <strong>{longDay(biggest.date)}</strong>,
            time: <strong>{duration(biggest.watch_s)}</strong>,
          })}
        </Line>
      </Words>
    </Slide>
  );
}

/** Every month of the answer: the last twelve months begin inside a thirteenth. Where the names do not all fit, every other
 *  one is left out, never the biggest month's: long ones (joulu, груд.) at any width, thirteen of any length on a phone. */
function Months({ names, seconds, peak }: { names: string[]; seconds: number[]; peak: number }) {
  const max = Math.max(1, seconds[peak]!);
  const long = names.some((name) => [...name].length > 4);
  return (
    <div
      className={cn('st-months st-in', names.length > 12 && 'is-thirteen', long && 'is-long')}
      style={{ '--n': names.length }}
    >
      {names.map((name, i) => (
        <div
          key={i}
          className={cn('st-month', i === peak && 'is-peak', (i - peak) % 2 !== 0 && 'is-odd')}
          style={{ '--h': seconds[i]! / max, '--i': i }}
        >
          <span className="st-month-bar">
            {i === peak && <span className="st-month-val">{max < 3600 ? duration(max) : num(hoursOf(max))}</span>}
          </span>
          <span className="st-month-name">{name}</span>
        </div>
      ))}
    </div>
  );
}
