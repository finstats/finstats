import { Accent, Chapter, PosterRow, PosterRowItem } from '@/recap/chapter';
import { CountUp } from '@/recap/reveal';
import { useYear } from '@/recap/year';
import { t, tNode } from '@/lib/i18n';

export function Discovery() {
  const { recap: { discovery }, voice } = useYear();
  if (!discovery) return null;
  const { new_series, finished_movies, finished_episodes, one_and_done } = discovery;
  if (!new_series && !finished_movies && !finished_episodes && !one_and_done.length) return null;

  return (
    <Chapter
      id="discovery"
      icon="compass"
      eyebrow={t('pages.recap.discovery')}
      mark={t('pages.recap.discovery_mark')}
      title={new_series
        ? tNode(`pages.recap.discovery_title.${voice.form}`, {
          name: voice.who,
          shows: <Accent>{t('terms.show', { count: new_series })}</Accent>,
        })
        : tNode('pages.recap.seen_end', { end: <Accent>{t('pages.recap.end')}</Accent> })}
      figures={[
        { value: <CountUp to={new_series} />, label: t('pages.recap.shows_started') },
        { value: <CountUp to={finished_movies} />, label: t('pages.recap.movies_finished') },
        { value: <CountUp to={finished_episodes} />, label: t('pages.recap.episodes_finished') },
      ]}
    >
      {one_and_done.length > 0 && (
        <div className="rc-once">
          <h3 className="rc-subhead">{t('pages.recap.one_and_done')}</h3>
          <p className="rc-note">{t('pages.recap.one_and_done_note')}</p>
          <PosterRow>
            {one_and_done.map((show) => (
              <PosterRowItem
                key={show.id ?? show.name}
                image={show.image_item_id}
                name={show.name}
                href={show.id && `/items/${show.id}`}
              />
            ))}
          </PosterRow>
        </div>
      )}
    </Chapter>
  );
}
