import { useState } from 'react';
import { dayMonth, longDate } from '@/recap/format';
import { Art, Big, Eyebrow, Line, Picture, Slide, trackOf, useRoll, useScene, useStory, Words } from '@/recap/stage';
import { periodOf, useYear } from '@/recap/year';
import { cn } from '@/finui/cn';
import { clockTime } from '@/lib/format';
import { t, tNode } from '@/lib/i18n';

const ROLL_MS = 2600, TELL_MS = 3000;
const dateOf = (seconds: number) => new Date(seconds * 1000);

/** The first thing that was watched: a clock runs from the period's start to it, and then it is shown. */
export function FirstScene() {
  const { recap, voice } = useYear();
  const story = useStory();
  const [told, setTold] = useState(false);
  const first = recap.records.first_play!;
  const start = recap.year === 'last12' ? recap.from : new Date(recap.year, 0, 1).getTime() / 1000;
  const clock = useRoll({ from: start, to: first.at, ms: ROLL_MS });

  useScene(() => {
    story.later(TELL_MS, () => {
      setTold(true);
      story.music(trackOf({ image_item_id: first.image_item_id, name: first.name }));
      story.pulse();
    });
  });

  const now = dateOf(clock.value), at = dateOf(first.at);
  return (
    <Slide className="st-center">
      <div className={cn('st-phase', told && 'is-gone')}>
        <Eyebrow>{t(`pages.recap.play.first_eyebrow.${voice.form}`, { name: voice.who })}</Eyebrow>
        <p className="st-ticker st-in">{`${dayMonth(now)} · ${clockTime(now)}`}</p>
      </div>
      <div className={cn('st-split st-phase', !told && 'is-later')}>
        <Art>
          <div className="st-cover-wrap">
            <Picture id={first.image_item_id} width={480} className="st-cover" />
          </div>
        </Art>
        <Words>
          <Eyebrow>{t('pages.recap.play.first_when', { day: longDate(at), time: clockTime(at) })}</Eyebrow>
          <Big>
            {recap.year === 'last12'
              ? tNode(`pages.recap.play.first_title_last12.${voice.form}`, { name: voice.who })
              : tNode(`pages.recap.play.first_title.${voice.form}`, { name: voice.who, year: periodOf(recap) })}
          </Big>
          <Line><strong>{first.name || t('pages.recap.unknown_title')}</strong></Line>
        </Words>
      </div>
    </Slide>
  );
}
