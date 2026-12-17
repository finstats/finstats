import type { ReactNode } from 'react';
import { Poster } from '@/components/media';
import { Accent, Chapter } from '@/recap/chapter';
import { dayRange, longDate, longDay } from '@/recap/format';
import type { Records as YearRecords } from '@/recap/types';
import { useYear } from '@/recap/year';
import { clockTime, duration } from '@/lib/format';
import { lang, t, tNode } from '@/lib/i18n';

const hourAndMinute = new Intl.DateTimeFormat(lang(), { hour: '2-digit', minute: '2-digit' });

export function Records() {
  const { recap, voice } = useYear();
  const cards = cardsOf(recap.records, recap.year !== 'last12');
  if (!cards.length) return null;

  return (
    <Chapter
      id="records"
      icon="trophy"
      eyebrow={t('pages.recap.records')}
      mark={t('pages.recap.records')}
      title={voice.form === 'you'
        ? tNode('pages.recap.records_title_you', { word: <Accent>{t('pages.recap.remember')}</Accent> })
        : tNode('pages.recap.records_title_other', { word: <Accent>{t('pages.recap.stood_out')}</Accent> })}
    >
      <div className="rc-records">
        {cards.map((card) => <RecordCard key={card.label} {...card} />)}
      </div>
    </Chapter>
  );
}

interface Card {
  label: string;
  value: ReactNode;
  context?: string | null;
  /** The title it is about, for its poster. */
  title?: { name?: string | null; image_item_id?: string | null };
}

function RecordCard({ label, value, context, title }: Card) {
  return (
    <article className="rc-record">
      {title && <Poster id={title.image_item_id} name={title.name} width={300} className="rc-record-poster" />}
      <div className="rc-record-text">
        <p className="rc-record-label">{label}</p>
        <p className="rc-record-value">{value}</p>
        {context && <p className="rc-record-context">{context}</p>}
      </div>
    </article>
  );
}

/** A card for every record there is, in their order. */
function cardsOf(records: YearRecords, isYear: boolean): Card[] {
  const { biggest_day: day, biggest_binge: binge, longest_streak: streak, longest_play: long } = records;
  const { most_rewatched: again, first_play: first, oldest_title: oldest } = records;
  const join = (...parts: (string | false | null | undefined)[]) => parts.filter(Boolean).join(' · ');
  const cards: Card[] = [];

  if (day) {
    cards.push({
      label: t('pages.recap.biggest_day'),
      value: duration(day.watch_s),
      context: join(longDay(day.date), t('terms.play', { count: day.plays })),
    });
  }
  if (binge) {
    const show = binge.series_name || t('pages.recap.one_show');
    cards.push({
      label: t('pages.recap.biggest_binge'),
      value: t('terms.episode', { count: binge.episodes }),
      context: join(
        t('pages.recap.binge_context', { show, day: longDay(binge.date) }),
        binge.watch_s > 0 && duration(binge.watch_s),
      ),
      title: { name: binge.series_name, image_item_id: binge.image_item_id },
    });
  }
  if (streak && streak.days > 1) {
    cards.push({
      label: t('pages.recap.longest_streak'),
      value: t('pages.recap.in_a_row', { count: streak.days }),
      context: dayRange(streak.from, streak.to),
    });
  }
  if (long) {
    cards.push({
      label: t('pages.recap.longest_play'),
      value: duration(long.duration_s),
      context: join(long.name, long.date && longDay(long.date)),
      title: long,
    });
  }
  if (again) {
    cards.push({
      label: t('pages.recap.most_rewatched'),
      value: t('pages.recap.times', { count: again.plays }),
      context: again.name,
      title: again,
    });
  }
  if (first) {
    const at = new Date(first.at * 1000);
    cards.push({
      label: isYear ? t('pages.recap.first_play_year') : t('pages.recap.first_play_period'),
      value: first.name || t('pages.recap.unknown_title'),
      context: first.at ? t('pages.recap.first_play_at', { day: longDate(at), time: clockTime(at, hourAndMinute) }) : null,
      title: first,
    });
  }
  if (oldest) {
    cards.push({
      label: t('pages.recap.oldest_title'),
      value: oldest.year ? t('pages.recap.from_year', { year: String(oldest.year) }) : oldest.name,
      context: oldest.name,
      title: oldest,
    });
  }
  return cards;
}
