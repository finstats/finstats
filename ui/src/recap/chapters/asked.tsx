import { Accent, Chapter, PosterRow, PosterRowItem } from '@/recap/chapter';
import { CountUp } from '@/recap/reveal';
import { useYear } from '@/recap/year';
import { t, tNode } from '@/lib/i18n';

/** What was asked for through Seerr, what arrived, and what was then watched. */
export function Asked() {
  const { recap: { requests }, voice } = useYear();
  if (!requests?.made) return null;

  const { made, available, watched, top } = requests;
  return (
    <Chapter
      id="asked"
      icon="download"
      eyebrow={t('pages.recap.asked')}
      mark={t('pages.recap.asked_mark')}
      title={tNode(`pages.recap.asked_title.${voice.form}`, {
        name: voice.who,
        requests: <Accent>{t('pages.recap.requests', { count: made })}</Accent>,
      })}
      figures={[
        { value: <CountUp to={made} />, label: t('pages.recap.asked') },
        { value: <CountUp to={available} />, label: t('pages.recap.arrived') },
        { value: <CountUp to={watched} />, label: t('pages.recap.watched_after') },
      ]}
    >
      {top.length > 0 && (
        <PosterRow>
          {top.map((title, i) => (
            <PosterRowItem
              key={title.item_id ?? i}
              image={title.image_item_id}
              name={title.title}
              href={title.item_id && `/items/${title.item_id}`}
            />
          ))}
        </PosterRow>
      )}
    </Chapter>
  );
}
