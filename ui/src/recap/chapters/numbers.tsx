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
      <div className="rc-tiles">
        <Tile icon="play" label={t('pages.recap.plays_label')}><CountUp to={totals.plays} /></Tile>
        <Tile icon="clock" label={t('terms.watch_time')} title={durationExact(totals.watch_s)}>
          <CountUp to={hours} format={(n) => t('units.hours', { count: rounded(n, hours >= 10) })} />
        </Tile>
        <Tile icon="layers" label={t('pages.recap.tile_titles')}><CountUp to={totals.distinct_items} /></Tile>
        <Tile icon="calendar" label={t('pages.recap.tile_days')}><CountUp to={totals.active_days} /></Tile>
        {streak && streak.days > 1 ? (
          <Tile icon="flame" label={t('pages.recap.tile_streak')} title={dayRange(streak.from, streak.to)}>
            <CountUp to={streak.days} />
          </Tile>
        ) : <Tile icon="flame" label={t('pages.recap.tile_streak')}>{t('common.none')}</Tile>}
        {rewatch ? (
          <Tile
            icon="repeat"
            label={t('pages.recap.tile_rewatches')}
            title={voice.form === 'you'
              ? t('pages.recap.rewatch_you', { count: rewatch.rewatches })
              : t('pages.recap.rewatch_other', { count: rewatch.rewatches })}
          >
            <CountUp to={rewatch.share * 100} format={(n) => pct(Math.round(n) / 100)} />
          </Tile>
        ) : <Tile icon="repeat" label={t('pages.recap.tile_rewatches')}>{t('common.none')}</Tile>}
      </div>
      <MadeOf totals={totals} />
    </Chapter>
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
