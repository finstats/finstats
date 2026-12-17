import { hoursOf } from '@/recap/format';
import { Art, Big, Eyebrow, Line, Picture, Pill, Slide, Words } from '@/recap/stage';
import { heroOf, saveCard } from '@/recap/share';
import type { Title } from '@/recap/types';
import { periodOf, useYear } from '@/recap/year';
import { num } from '@/lib/format';
import { t } from '@/lib/i18n';

export interface OutroProps {
  /** Plays the story from the start. */
  onAgain: () => void;
  onClose: () => void;
}

export function OutroScene({ onAgain, onClose }: OutroProps) {
  const year = useYear(), { recap, voice } = year;
  const period = periodOf(recap);
  return (
    <Slide className="st-split st-outro">
      <Words>
        <Eyebrow>{recap.in_progress ? t('pages.recap.play.outro_eyebrow_so_far', { year: period }) : period}</Eyebrow>
        <Big>{recap.in_progress ? t('pages.recap.play.outro_big_so_far') : t('pages.recap.play.outro_big')}</Big>
        <Line>{t(`pages.recap.play.outro_line.${voice.form}`, { name: voice.who })}</Line>
        <div className="st-actions st-in">
          <Pill icon="download" className="is-solid" onClick={() => void saveCard(year)}>{t('pages.recap.play.save')}</Pill>
          <Pill icon="repeat" onClick={onAgain}>{t('pages.recap.play.again')}</Pill>
          <Pill icon="x" onClick={onClose}>{t('pages.recap.play.close')}</Pill>
        </div>
      </Words>
      <Art>
        <Summary />
      </Art>
    </Slide>
  );
}

/** The year on one card: what "Save the card" draws as a picture (share.ts). */
function Summary() {
  const { recap, voice } = useYear();
  const play = recap.play!;
  const named = (titles: Title[]) => titles.slice(0, 5).map((title) => <li key={title.id}>{title.name}</li>);
  const viewer = voice.form === 'server' ? null : recap.persona;
  return (
    <div className="st-summary st-in">
      <div className="st-summary-art">
        <Picture id={heroOf(play)?.image_item_id} width={480} className="st-summary-img" />
      </div>
      <div className="st-summary-cols">
        <div>
          <i>{t('pages.recap.play.sum_shows')}</i>
          <ol>{named(play.shows)}</ol>
        </div>
        <div>
          <i>{t('pages.recap.play.sum_movies')}</i>
          <ol>{named(play.movies)}</ol>
        </div>
      </div>
      <div className="st-summary-cols">
        <div>
          <i>{t('pages.recap.play.sum_hours')}</i>
          <b>{num(hoursOf(recap.totals.watch_s))}</b>
        </div>
        <div>
          <i>{viewer ? t('pages.recap.play.sum_viewer') : t('pages.recap.plays_label')}</i>
          <b>{viewer ? t(`pages.recap.persona.name.${viewer.key}`) : num(recap.totals.plays)}</b>
        </div>
      </div>
      <p className="st-summary-foot">
        <img src="/assets/mark-dark.svg" alt="" />
        {t('pages.recap.play.sum_foot', { year: periodOf(recap) })}
      </p>
    </div>
  );
}
