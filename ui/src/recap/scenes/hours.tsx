import { useEffect, useState } from 'react';
import { hoursOf, rounded } from '@/recap/format';
import { Big, Chip, Line, Slide, useRoll, useScene, useStory } from '@/recap/stage';
import { useYear } from '@/recap/year';
import { cn } from '@/finui/cn';
import { num } from '@/lib/format';
import { t, tNode } from '@/lib/i18n';

const COUNT_MS = 3400;
/** The words that grow with the count: `praise.0` to `praise.5`. */
const PRAISES = 6;

/** The hours watched, counted up with words that grow more impressed. */
export function HoursScene() {
  const { recap: { totals, rank }, voice } = useYear();
  const story = useStory();
  const [counting, setCounting] = useState(false);
  const [over, setOver] = useState(false);
  useScene(() => {
    story.later(1800, () => setCounting(true));
    story.later(5600, () => setOver(true));
  });

  const days = hoursOf(totals.watch_s) / 24;
  const active = <strong>{t('pages.recap.play.days_n', { count: totals.active_days })}</strong>;
  return (
    <Slide className="st-center">
      <div className={cn('st-phase', counting && 'is-gone')}>
        <Big>{tNode(`pages.recap.play.hours_title.${voice.form}`, { name: voice.who })}</Big>
        <Line>{t('pages.recap.play.hours_kept')}</Line>
      </div>
      <div className={cn('st-phase st-count-block', !counting && 'is-later')}>
        <Count to={Math.round(hoursOf(totals.watch_s))} going={counting} />
        <p className="st-unit st-in">{t('pages.recap.play.hours_unit')}</p>
        <div className={cn('st-after', over && 'is-shown')}>
          <Line>
            {days >= 1
              ? tNode('pages.recap.play.hours_days', { days: <strong>{rounded(days)}</strong>, active })
              : tNode('pages.recap.play.hours_spread', { active })}
          </Line>
          {!!rank?.position && rank.of > 1 && (
            <Chip icon="trophy">{t('pages.recap.rank', { position: rank.position, count: rank.of })}</Chip>
          )}
        </div>
      </div>
    </Slide>
  );
}

function Count({ to, going }: { to: number; going: boolean }) {
  const story = useStory();
  const { value, share } = useRoll({ from: 0, to, ms: COUNT_MS, going });
  const praise = Math.min(PRAISES - 1, Math.floor(share * PRAISES));
  useEffect(() => {
    if (praise > 0) story.pulse(0.5);
  }, [praise]);
  return (
    <>
      <p className="st-eyebrow st-in">{t(`pages.recap.play.praise.${praise}`)}</p>
      <p className="st-count st-in">{num(value)}</p>
    </>
  );
}
