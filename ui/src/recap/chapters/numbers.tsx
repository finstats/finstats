import type { ReactNode } from 'react';
import { Icon } from '@/components/ui/icon';
import { Accent, Chapter, orStop, RankBars } from '@/recap/chapter';
import { dayRange, hoursOf, rounded } from '@/recap/format';
import { CountUp } from '@/recap/reveal';
import type { Totals } from '@/recap/types';
import { periodOf, useYear } from '@/recap/year';
import type { IconName } from '@/finui/icons';
import { duration, durationExact, pct } from '@/lib/format';
import { t, tNode } from '@/lib/i18n';

export function Numbers() {
  const { recap, voice } = useYear();
  const { totals, rewatch } = recap;
  const streak = recap.records.longest_streak;
  const longStreak = streak && streak.days > 1 ? streak : undefined;
  const hours = hoursOf(totals.watch_s), days = hours / 24;
  const daysSaid = days >= 10 ? Math.round(days) : Math.round(days * 10) / 10;

  return (
    <Chapter
      id="numbers"
      icon="chart"
      eyebrow={t('pages.recap.numbers_eyebrow')}
      mark={recap.year === 'last12' ? '365' : periodOf(recap)}
      title={tNode(`pages.recap.numbers_title.${voice.form}`, {
        name: voice.who,
        numbers: <Accent>{t('pages.recap.numbers_word')}</Accent>,
      })}
      lead={<>
        {tNode(`pages.recap.numbers_lead.${voice.form}`, {
          name: voice.who,
          times: <strong>{t('pages.recap.times', { count: totals.plays })}</strong>,
          titles: <strong>{t('pages.recap.different_titles', { count: totals.distinct_items })}</strong>,
        })}
        {orStop(days >= 1 && t('pages.recap.numbers_days', { count: daysSaid }))}
      </>}
    >
      <NumberTiles
        figure={(tile) => {
          switch (tile) {
            case 'plays': return <CountUp to={totals.plays} />;
            case 'time': return <CountUp to={hours} format={(n) => t('units.hours', { count: rounded(n, hours >= 10) })} />;
            case 'titles': return <CountUp to={totals.distinct_items} />;
            case 'days': return <CountUp to={totals.active_days} />;
            case 'streak': return longStreak ? <CountUp to={longStreak.days} /> : t('common.none');
            case 'rewatches':
              return rewatch ? <CountUp to={rewatch.share * 100} format={(n) => pct(Math.round(n) / 100)} /> : t('common.none');
          }
        }}
        hints={{
          time: durationExact(totals.watch_s),
          streak: longStreak && dayRange(longStreak.from, longStreak.to),
          rewatches: rewatch && t(`pages.recap.rewatch_${voice.form === 'you' ? 'you' : 'other'}`, { count: rewatch.rewatches }),
        }}
      />
      <MadeOf totals={totals} />
    </Chapter>
  );
}

type TileName = 'plays' | 'time' | 'titles' | 'days' | 'streak' | 'rewatches';

interface NumberTilesProps {
  figure: (tile: TileName) => ReactNode;
  hints?: Partial<Record<TileName, string | null>>;
}

/** What the year is counted in. */
export function NumberTiles({ figure, hints = {} }: NumberTilesProps) {
  const tiles: [TileName, IconName, string][] = [
    ['plays', 'play', t('pages.recap.plays_label')],
    ['time', 'clock', t('terms.watch_time')],
    ['titles', 'layers', t('pages.recap.tile_titles')],
    ['days', 'calendar', t('pages.recap.tile_days')],
    ['streak', 'flame', t('pages.recap.tile_streak')],
    ['rewatches', 'repeat', t('pages.recap.tile_rewatches')],
  ];
  return (
    <div className="rc-tiles">
      {tiles.map(([name, icon, label]) => (
        <Tile key={name} icon={icon} label={label} title={hints[name] ?? undefined}>{figure(name)}</Tile>
      ))}
    </div>
  );
}

/** A square for a figure. The icon is only a signpost; the number does the talking. */
function Tile({ icon, label, title, children }: { icon: IconName; label: string; title?: string; children: ReactNode }) {
  return (
    <div className="rc-tile" title={title}>
      <span className="rc-tile-icon" aria-hidden="true"><Icon name={icon} size={18} /></span>
      <span className="rc-tile-num">{children}</span>
      <span className="rc-tile-label">{label}</span>
    </div>
  );
}

/** How the watch time was shared between episodes, films and music, when there was more than one of them. */
function MadeOf({ totals }: { totals: Totals }) {
  const kinds = [
    { name: t('pages.recap.episodes_label'), watch_s: totals.episode_watch_s, plays: totals.episodes },
    { name: t('pages.recap.movies_label'), watch_s: totals.movie_watch_s, plays: totals.movies },
    { name: t('pages.recap.music_label'), watch_s: totals.track_watch_s, plays: totals.tracks },
  ].filter((kind) => kind.plays > 0).sort((a, b) => b.watch_s - a.watch_s);
  if (kinds.length < 2) return null;

  return (
    <div className="rc-split">
      <h3 className="rc-subhead">{t('pages.recap.made_of')}</h3>
      <RankBars rows={kinds} value={(kind) => `${duration(kind.watch_s)} · ${t('terms.play', { count: kind.plays })}`} />
    </div>
  );
}
