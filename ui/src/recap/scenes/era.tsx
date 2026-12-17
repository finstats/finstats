import { Accent, Art, Big, Eyebrow, Line, Picture, Slide, useRoll, useScene, useStory, Words } from '@/recap/stage';
import type { Era } from '@/recap/types';
import { useYear } from '@/recap/year';
import { t, tNode } from '@/lib/i18n';

const ROLL_MS = 2600;

/** "the early 80s", "the late 2010s": a decade and its part, in the page's language. */
function nameOf({ decade, part }: Era): string {
  const said = decade >= 1900 && decade < 2000
    ? t('pages.recap.play.decade_short', { n: String(decade % 100).padStart(2, '0') })
    : t('pages.recap.play.decade_long', { n: String(decade) });
  return t(`pages.recap.play.era_name.${part}`, { decade: said });
}

/** How old what was watched is: a year that runs backwards over a record. */
export function EraScene() {
  const { recap, voice } = useYear();
  const story = useStory();
  const era = recap.play!.era!, { from, to, oldest } = era;
  const year = useRoll({ from: new Date().getFullYear(), to: era.year, ms: ROLL_MS });
  useScene(() => story.later(ROLL_MS, () => story.pulse()));

  return (
    <Slide className="st-split">
      <Art>
        <div className="st-vinyl st-in">
          <div className="st-vinyl-disc">
            <Picture id={oldest?.image_item_id} width={300} className="st-vinyl-label" />
          </div>
          <p className="st-count st-in">{Math.round(year.value)}</p>
        </div>
      </Art>
      <Words>
        <Eyebrow>{t(`pages.recap.play.era_eyebrow.${voice.form}`, { name: voice.who })}</Eyebrow>
        <Big>{tNode('pages.recap.play.era_title', { era: <Accent>{nameOf(era)}</Accent> })}</Big>
        <Line>
          {from && to && nameOf(from) !== nameOf(to) && <>
            {tNode('pages.recap.play.era_moved', {
              from: <strong>{nameOf(from)}</strong>,
              to: <strong>{nameOf(to)}</strong>,
            })}
            {' '}
          </>}
          {oldest && tNode('pages.recap.play.era_oldest', {
            title: <strong>{oldest.name}</strong>,
            year: String(oldest.year),
          })}
        </Line>
      </Words>
    </Slide>
  );
}
