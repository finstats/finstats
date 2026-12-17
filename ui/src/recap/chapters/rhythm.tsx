import { Fragment, type ReactNode, useState } from 'react';
import { Segmented } from '@/components/ui/segmented';
import { Poster } from '@/components/media';
import { type Bar, BarStrip } from '@/recap/bar-strip';
import { Accent, Chapter, orStop } from '@/recap/chapter';
import { indexOfMax, monthAndYear, monthName, monthOf, monthShort, onTheHour, WEEKDAYS, WEEKDAYS_SHORT } from '@/recap/format';
import type { Month, Recap } from '@/recap/types';
import { useYear, type Voice } from '@/recap/year';
import { duration, pct } from '@/lib/format';
import { t, tNode } from '@/lib/i18n';

type Tab = 'hours' | 'days' | 'months';
/** The same watch time, laid out one way: what its headline and its lead say, and the bars. */
interface Rhythm { title: ReactNode; lead: ReactNode; plot: ReactNode }

const TABS: { value: Tab; label: string; seconds: (recap: Recap) => number[] }[] = [
  { value: 'hours', label: t('pages.recap.tab_hours'), seconds: ({ hours }) => hours },
  { value: 'days', label: t('pages.recap.tab_days'), seconds: ({ weekdays }) => weekdays },
  { value: 'months', label: t('pages.recap.tab_months'), seconds: ({ months }) => months.map((month) => month.watch_s) },
];

/** When it was watched. Hours, weekdays and months share one chapter; the headline follows whichever is showing. */
export function Rhythm() {
  const { recap, voice } = useYear();
  const tabs = TABS.filter((tab) => tab.seconds(recap).some((seconds) => seconds > 0));
  const [chosen, setTab] = useState<Tab>('days');
  const tab = tabs.find((each) => each.value === chosen) ?? tabs[0];
  if (!tab) return null;

  const { title, lead, plot } = RHYTHMS[tab.value](recap, voice);
  return (
    <Chapter
      id="rhythm"
      icon="activity"
      eyebrow={t('pages.recap.rhythm')}
      mark={t('pages.recap.rhythm_mark')}
      title={title}
      lead={lead}
    >
      {tabs.length > 1 && (
        <Segmented label={t('pages.recap.rhythm_by')} value={tab.value} options={tabs} onChange={setTab} />
      )}
      <div className="rc-plot">
        <Fragment key={tab.value}>{plot}</Fragment>
      </div>
    </Chapter>
  );
}

const RHYTHMS: Record<Tab, (recap: Recap, voice: Voice) => Rhythm> = {
  hours: ({ hours, totals }, voice) => {
    const peak = indexOfMax(hours), next = (hour: number) => onTheHour((hour + 1) % 24);
    return {
      title: tNode(`pages.recap.hours_title.${voice.form}`, { name: voice.who, hour: <Accent>{onTheHour(peak)}</Accent> }),
      lead: <>
        {tNode('pages.recap.hours_lead', {
          time: <strong>{duration(hours[peak])}</strong>,
          from: onTheHour(peak),
          to: next(peak),
        })}
        {orStop(totals.watch_s > 0 && t('pages.recap.hours_share', { pct: pct(hours[peak]! / totals.watch_s) }))}
      </>,
      plot: (
        <BarStrip
          bars={hours.map((seconds, hour) => ({
            label: String(hour).padStart(2, '0'),
            title: `${onTheHour(hour)} – ${next(hour)}`,
            seconds,
          }))}
          label={t('pages.recap.hours_aria')}
          head={t('pages.recap.head_hour')}
          labelEvery={3}
          className="rc-bars-24"
        />
      ),
    };
  },

  days: ({ weekdays }) => {
    const peak = indexOfMax(weekdays), average = weekdays.reduce((sum, seconds) => sum + seconds, 0) / 7;
    const over = weekdays[peak]! / average - 1;
    return {
      title: tNode('pages.recap.days_title_crown', { weekday: <Accent>{WEEKDAYS[peak]}</Accent> }),
      lead: <>
        {tNode('pages.recap.days_lead', { time: <strong>{duration(weekdays[peak])}</strong>, weekday: WEEKDAYS[peak] })}
        {orStop(over >= 0.05 && t('pages.recap.days_over', { pct: pct(over) }))}
      </>,
      plot: (
        <BarStrip
          bars={weekdays.map((seconds, day) => ({ label: WEEKDAYS_SHORT[day]!, title: WEEKDAYS[day]!, seconds }))}
          label={t('pages.recap.weekday_aria')}
          head={t('pages.recap.head_weekday')}
          className="rc-bars-7"
        />
      ),
    };
  },

  months: ({ months }) => {
    const best = months[indexOfMax(months.map((month) => month.watch_s))]!;
    const years = new Set(months.map((month) => month.month.slice(0, 4)));
    const nameOf = (month: Month) => (years.size > 1 ? monthAndYear : monthName)(monthOf(month.month));
    return {
      title: tNode('pages.recap.month_title', { month: <Accent>{monthName(monthOf(best.month))}</Accent> }),
      lead: <>
        {tNode('pages.recap.month_lead', { time: <strong>{duration(best.watch_s)}</strong> })}
        {orStop(best.top?.name && t('pages.recap.month_most', { title: best.top.name }))}
      </>,
      plot: <>
        <BarStrip
          bars={months.map((month): Bar => ({
            label: monthShort(monthOf(month.month)),
            title: nameOf(month),
            seconds: month.watch_s,
            note: month.top?.name && t('pages.recap.month_mostly', { title: month.top.name }),
            foot: <MonthFoot month={month} />,
          }))}
          label={t('pages.recap.month_aria')}
          head={t('pages.recap.head_month')}
          className="rc-bars-months"
        />
        <table className="sr-only">
          <caption>{t('pages.recap.month_caption')}</caption>
          <tbody>
            {months.map((month) => (
              <tr key={month.month}>
                <td>{nameOf(month)}</td>
                <td>{month.top?.name || t('pages.recap.nothing')}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </>,
    };
  },
};

/** The title most watched in it. */
function MonthFoot({ month: { top } }: { month: Month }) {
  return (
    <span className="rc-col-foot" title={top?.name || undefined}>
      {top && <Poster id={top.image_item_id} name={top.name} className="fui-poster--xs" />}
      {top && <span className="rc-col-foot-name">{top.name}</span>}
    </span>
  );
}
