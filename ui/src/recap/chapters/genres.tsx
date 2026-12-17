import { Accent, Chapter, orStop, RankBars } from '@/recap/chapter';
import { CountUp } from '@/recap/reveal';
import { useYear } from '@/recap/year';
import { duration, pct } from '@/lib/format';
import { t, tNode } from '@/lib/i18n';

export function Genres() {
  const { recap, voice } = useYear();
  const { top_genres: rows, genres } = recap;
  const [first, second] = rows;
  if (!first) return null;

  // "a Drama fan", "an Action fan".
  const vowel = /^[aeiou]/i.test(first.name);
  const named = { name: voice.who, genre: <Accent>{first.name}</Accent> };
  return (
    <Chapter
      id="genres"
      icon="tag"
      eyebrow={t('pages.recap.genres')}
      mark={first.name}
      title={vowel
        ? tNode(`pages.recap.genres_title_an.${voice.form}`, named)
        : tNode(`pages.recap.genres_title.${voice.form}`, named)}
      lead={<>
        {tNode('pages.recap.genres_lead', {
          genre: <strong>{first.name}</strong>,
          time: <strong>{duration(first.watch_s)}</strong>,
          plays: <strong>{t('terms.play', { count: first.plays })}</strong>,
        })}
        {orStop(second && t('pages.recap.genres_close', { genre: second.name }))}
      </>}
      figures={[
        !!genres?.count && {
          value: <CountUp to={genres.count} />,
          label: t('pages.recap.genres_word', { count: genres.count }),
        },
        !!genres?.watch_s && {
          value: <CountUp to={(first.watch_s / genres.watch_s) * 100} format={(n) => pct(Math.round(n) / 100)} />,
          label: t('pages.recap.stat_was', { genre: first.name }),
        },
        { value: <CountUp to={first.plays} />, label: t('pages.recap.plays_label') },
      ]}
    >
      <RankBars rows={rows} value={(row) => duration(row.watch_s)} />
      <p className="rc-note">{t('pages.recap.genres_note')}</p>
    </Chapter>
  );
}
