import { dayMonth } from '@/recap/format';
import { Accent, Art, Big, Eyebrow, Line, Picture, Slide, trackOf, useScene, useStory, Words } from '@/recap/stage';
import { useYear } from '@/recap/year';
import { t, tNode } from '@/lib/i18n';

/** The shows begun that year, on a ring that turns. */
export function DiscoveriesScene() {
  const { recap, voice } = useYear();
  const story = useStory();
  const shows = recap.play!.new_shows.slice(0, 8), longest = shows[0]!;
  const count = recap.discovery?.new_series || shows.length;
  useScene(() => story.music(trackOf(longest)));

  return (
    <Slide className="st-split">
      <Art>
        <div className="st-orbit-stage st-in">
          <div className="st-orbit">
            {shows.map((show, i) => (
              <div key={show.id} className="st-orbit-item" style={{ '--i': i, '--n': shows.length }}>
                <Picture id={show.image_item_id} width={160} className="st-orbit-img is-round" alt={show.name ?? ''} />
              </div>
            ))}
          </div>
        </div>
      </Art>
      <Words>
        <Eyebrow>{t('pages.recap.play.new_eyebrow')}</Eyebrow>
        <Big>
          {tNode(`pages.recap.play.new_big.${voice.form}`, {
            name: voice.who,
            shows: <Accent>{t('pages.recap.play.new_shows_n', { count })}</Accent>,
          })}
        </Big>
        <Line>
          {tNode('pages.recap.play.new_line', {
            title: <strong>{longest.name}</strong>,
            day: dayMonth(new Date(longest.first_at * 1000)),
          })}
        </Line>
      </Words>
    </Slide>
  );
}
