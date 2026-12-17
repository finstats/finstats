import { Accent, Chapter } from '@/recap/chapter';
import { hoursOf } from '@/recap/format';
import { CountUp } from '@/recap/reveal';
import { useYear } from '@/recap/year';
import { pct } from '@/lib/format';
import { t, tNode } from '@/lib/i18n';

/** The year against the one before it. */
export function Versus() {
  const { recap: { versus: before, totals, year } } = useYear();
  if (!before?.watch_s) return null;

  const change = Math.round(((totals.watch_s - before.watch_s) / before.watch_s) * 100);
  const then = { year: String(before.year) }, share = { pct: pct(Math.abs(change) / 100) };
  return (
    <Chapter
      id="versus"
      icon="chart"
      eyebrow={t('pages.recap.versus_eyebrow', then)}
      mark={t('pages.recap.versus_mark')}
      title={tNode('pages.recap.versus_title', {
        ...then,
        change: <Accent>{change >= 0 ? t('pages.recap.versus_more', share) : t('pages.recap.versus_less', share)}</Accent>,
      })}
      figures={[
        { value: <CountUp to={hoursOf(totals.watch_s)} />, label: t('pages.recap.hours_in', { year: String(year) }) },
        { value: <CountUp to={hoursOf(before.watch_s)} />, label: t('pages.recap.hours_in', then) },
        { value: <CountUp to={before.plays} />, label: t('pages.recap.plays_in', then) },
      ]}
    />
  );
}
