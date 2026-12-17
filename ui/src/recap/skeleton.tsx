// The recap while it is read: its opening and its first two chapters, made of the parts they are made of, with a bar where
// each text will be. The words under the bars are the page's own, so they break where the real ones do and nothing moves
// when the year comes. What is the same every year (the lines over the headlines, what the tiles count) is there at once.

import type { ReactNode } from 'react';
import { Skeleton } from '@/components/ui/skeleton';
import type { IconName } from '@/finui/icons';
import { t } from '@/lib/i18n';
import { Eyebrow } from './chapter';
import { NumberTiles } from './chapters/numbers';

/** About as long as a title is. */
const A_TITLE = '000 000 0000';

export function RecapSkeleton() {
  const year = String(new Date().getFullYear());
  return (
    <>
      <header className="rc-hero">
        <div className="rc-years" aria-hidden="true"><Skeleton className="rc-sk-years" /></div>
        <div className="rc-hero-main">
          <div className="rc-hero-text">
            <Eyebrow icon="recap">{t('pages.recap.eyebrow_year')}</Eyebrow>
            <p className="rc-hero-title" aria-hidden="true"><Words>{t('pages.recap.hero_title_year.you', { year })}</Words></p>
            <p className="rc-hero-line" aria-hidden="true">
              <Text>
                {t('pages.recap.hero_line', {
                  hours: t('pages.recap.hours.other', { count: 100 }),
                  plays: t('terms.play', { count: 100 }),
                  titles: t('terms.title', { count: 100 }),
                })}
              </Text>
            </p>
            <div className="rc-hero-actions" aria-hidden="true">
              <span className="rc-hero-buttons">
                <Skeleton className="rc-sk-play" />
                <Skeleton className="rc-sk-share" />
              </span>
              <Skeleton className="rc-sk-rank" />
            </div>
          </div>
          <div className="rc-fan rc-sk-fan" aria-hidden="true">
            {times(5, (i) => <span key={i} />)}
          </div>
        </div>
        <Wave />
      </header>
      <Chapter
        icon="chart"
        eyebrow={t('pages.recap.numbers_eyebrow')}
        title={t('pages.recap.numbers_title.you', { numbers: t('pages.recap.numbers_word') })}
        tail={t('pages.recap.numbers_days', { count: 10 })}
      >
        <NumberTiles figure={() => <Words>000</Words>} />
        <div className="rc-split" aria-hidden="true">
          <p className="rc-subhead"><Text>{t('pages.recap.made_of')}</Text></p>
          <div className="rc-rankbars">
            {['100%', '45%', '20%'].map((width) => (
              <div key={width} className="rc-rankbar">
                <span className="rc-rankbar-name"><Text>{t('pages.recap.episodes_label')}</Text></span>
                <span className="rc-rankbar-track"><Skeleton className="rc-rankbar-fill" style={{ width }} /></span>
                <span className="rc-rankbar-val mono"><Text>{t('terms.play', { count: 100 })}</Text></span>
              </div>
            ))}
          </div>
        </div>
      </Chapter>
      <Chapter icon="tv" eyebrow={t('pages.recap.top_shows')} title={t('pages.recap.shows_title.you', { title: A_TITLE })}>
        <div className="rc-top" aria-hidden="true">
          <div className="rc-feature">
            <Skeleton className="fui-poster rc-feature-poster" />
            <div className="rc-feature-text">
              <span className="rc-rank-big mono">#1</span>
              <p className="rc-feature-name"><Words>{A_TITLE}</Words></p>
              <div className="rc-facts">
                {[t('terms.watch_time'), t('pages.recap.episodes_label'), t('pages.recap.plays_label')].map((label) => (
                  <dl key={label}>
                    <dt>{label}</dt>
                    <dd className="mono"><Text>000</Text></dd>
                  </dl>
                ))}
              </div>
            </div>
          </div>
          <div className="rc-ranked">
            {times(4, (i) => (
              <div key={i} className="rc-ranked-row">
                <span className="rc-ranked-n mono">{i + 2}</span>
                <Skeleton className="fui-poster fui-poster--sm" />
                <div className="rc-ranked-main">
                  <span className="rc-ranked-name"><Text>{A_TITLE}</Text></span>
                  <span className="rc-ranked-sub"><Text>{t('terms.episode', { count: 10 })}</Text></span>
                </div>
                <span className="rc-ranked-val mono"><Text>00h 00m</Text></span>
              </div>
            ))}
          </div>
        </div>
      </Chapter>
    </>
  );
}

function Chapter({ icon, eyebrow, title, tail, children }: { icon: IconName; eyebrow: string; title: string; tail?: string; children: ReactNode }) {
  return (
    <section className="rc-chapter">
      <Eyebrow icon={icon}>{eyebrow}</Eyebrow>
      <p className="rc-title" aria-hidden="true"><Words>{title}</Words></p>
      <p className="rc-lead" aria-hidden="true">
        <Text>
          {t('pages.recap.numbers_lead.you', {
            times: t('pages.recap.times', { count: 100 }),
            titles: t('pages.recap.different_titles', { count: 100 }),
          })}
          {tail}
        </Text>
      </p>
      {children}
    </section>
  );
}

const WEEKS = 53;
/** Some even swell, the same every time: it says "a waveform" and nothing about anybody's year. */
const heightOf = (week: number) => `${Math.round(42 + 22 * Math.sin(week * 0.55) + 12 * Math.sin(week * 1.7))}%`;

function Wave() {
  return (
    <div className="rc-wave-wrap" aria-hidden="true">
      <div className="rc-wave" style={{ gridTemplateColumns: `repeat(${WEEKS}, minmax(0, 1fr))` }}>
        {times(WEEKS, (i) => (
          <span key={i} className="rc-wave-slot"><Skeleton className="rc-wave-bar" style={{ height: heightOf(i) }} /></span>
        ))}
      </div>
      <div className="rc-wave-months"><span className="mono">&nbsp;</span></div>
      <p className="rc-note rc-sk-caption"><Text>{t('pages.recap.wave_caption', { week: '00.00 - 00.00', time: '00h 00m' })}</Text></p>
    </div>
  );
}

/** A bar a line, for running text. */
const Text = ({ children }: { children: ReactNode }) => <span className="fui-skeleton rc-sk-text">{children}</span>;

/** A bar a word, for a headline: its lines stand closer than bars over whole lines have room for. */
const Words = ({ children }: { children: string }) => (
  <>{children.split(/\s+/).map((word, i) => <span key={i}>{i > 0 && ' '}<span className="fui-skeleton rc-sk-word">{word}</span></span>)}</>
);

const times = <T,>(count: number, draw: (i: number) => T) => Array.from({ length: count }, (_, i) => draw(i));
