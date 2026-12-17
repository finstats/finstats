import { Accent, Chapter, orStop, Tail } from '@/recap/chapter';
import { dayRange, longDay, pluralOf } from '@/recap/format';
import type { Records } from '@/recap/types';
import { YearMap } from '@/recap/year-map';
import { useYear, type Voice } from '@/recap/year';
import { duration, num } from '@/lib/format';
import { t, tNode } from '@/lib/i18n';

/** The year in days. */
export function Days() {
  const { recap, voice } = useYear();
  const days = recap.totals.active_days;
  if (!recap.months.length || !days) return null;

  return (
    <Chapter
      id="days"
      icon="calendar"
      eyebrow={t(`pages.recap.days_eyebrow.${voice.form}`, { name: voice.who })}
      mark={t('pages.recap.days_mark')}
      title={tNode(`pages.recap.days_on.${pluralOf(days)}`, { count: <Accent>{num(days)}</Accent> })}
      lead={bestDays(recap.records, voice)}
    >
      <YearMap recap={recap} />
    </Chapter>
  );
}

/** The longest streak and the biggest day, or whichever of them there was. */
function bestDays({ longest_streak: streak, biggest_day: biggest }: Records, voice: Voice) {
  if (streak && streak.days > 1) {
    return (
      <>
        {tNode(`pages.recap.streak_lead.${voice.form}`, {
          name: voice.who,
          days: <strong>{t('pages.recap.streak_days', { count: streak.days })}</strong>,
          range: dayRange(streak.from, streak.to),
        })}
        {orStop(biggest && t('pages.recap.biggest_tail', { day: longDay(biggest.date), time: duration(biggest.watch_s) }))}
      </>
    );
  }
  if (!biggest) return null;
  return (
    <>
      {tNode('pages.recap.biggest_lead', { day: <strong>{longDay(biggest.date)}</strong> })}
      <Tail>{t('pages.recap.biggest_lead_tail', { time: duration(biggest.watch_s) })}</Tail>
    </>
  );
}
