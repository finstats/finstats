import { Accent, Chapter, PosterRow, PosterRowItem } from '@/recap/chapter';
import { dayMonth } from '@/recap/format';
import { useYear } from '@/recap/year';
import { parseDay } from '@/lib/format';
import { t, tNode } from '@/lib/i18n';

/** Seen to the end, and left for later, by the same "seen" as the profile's progress bars. */
export function Finished() {
  const { finished } = useYear().recap;
  if (!finished?.count && !finished?.dropped_count) return null;

  const { count, series, dropped } = finished;
  return (
    <Chapter
      id="finished"
      icon="check"
      eyebrow={t('pages.recap.finished')}
      mark={t('pages.recap.finished_mark')}
      title={count
        ? tNode('pages.recap.finished_title', { shows: <Accent>{t('terms.show', { count })}</Accent> })
        : tNode('pages.recap.left_title', { later: <Accent>{t('pages.recap.later')}</Accent> })}
    >
      {series.length > 0 && (
        <PosterRow>
          {series.map((show) => (
            <PosterRowItem
              key={show.id}
              image={show.image_item_id}
              name={show.name}
              href={`/items/${show.id}`}
              note={`${t('terms.episode', { count: show.episodes })} · ${dayMonth(parseDay(show.finished_on))}`}
            />
          ))}
        </PosterRow>
      )}
      {dropped.length > 0 && (
        <div className="rc-once">
          <h3 className="rc-subhead">{t('pages.recap.left_for_later')}</h3>
          <p className="rc-note">{t('pages.recap.dropped_note')}</p>
          <PosterRow>
            {dropped.map((show) => (
              <PosterRowItem
                key={show.id}
                image={show.image_item_id}
                name={show.name}
                href={`/items/${show.id}`}
                note={t('pages.recap.seen_of', { seen: show.seen, count: show.total })}
              />
            ))}
          </PosterRow>
        </div>
      )}
    </Chapter>
  );
}
