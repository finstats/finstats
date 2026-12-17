import { type ReactNode, useState } from 'react';
import { Accent, Eyebrow } from '@/recap/chapter';
import { hoursOf, pluralOf, rounded } from '@/recap/format';
import { CountUp, RevealedProvider, useReveal } from '@/recap/reveal';
import type { Recap } from '@/recap/types';
import { Waveform } from '@/recap/waveform';
import { periodOf, useYear } from '@/recap/year';
import { cn } from '@/finui/cn';
import { imgItem } from '@/lib/api';
import { pct } from '@/lib/format';
import { t, tNode } from '@/lib/i18n';

export interface HeroProps {
  /** The choice of period, over the headline. */
  picker: ReactNode;
  /** What can be done with the year: played, shared. */
  actions: ReactNode;
}

/** The opening: the year "replayed", the posters that filled it, and a waveform of its weeks. */
export function Hero({ picker, actions }: HeroProps) {
  const { recap, voice } = useYear();
  const period = periodOf(recap);
  const { ref, shown } = useReveal<HTMLElement>(period);
  const title = recap.year === 'last12'
    ? tNode(`pages.recap.hero_title_last12.${voice.form}`, {
      name: voice.who,
      months: <Accent>{t('pages.recap.twelve_months')}</Accent>,
    })
    : tNode(`pages.recap.hero_title_year.${voice.form}`, { name: voice.who, year: <Accent>{period}</Accent> });

  return (
    <header ref={ref} className={cn('rc-hero rc-reveal', shown && 'is-in')}>
      <RevealedProvider value={shown}>
        {picker}
        <div className="rc-hero-main">
          <div className="rc-hero-text">
            <Eyebrow icon="recap">{t('pages.recap.eyebrow_year')}</Eyebrow>
            <h2 className="rc-hero-title">{title}</h2>
            <HeroLine totals={recap.totals} />
            {/* The buttons and the rank sit in one row with room between them, and wrap on a narrow screen. */}
            <div className="rc-hero-actions">
              {actions}
              <Rank rank={recap.rank} />
            </div>
          </div>
          <Fan recap={recap} />
        </div>
        <Waveform recap={recap} />
      </RevealedProvider>
    </header>
  );
}

function HeroLine({ totals }: Pick<Recap, 'totals'>) {
  const hours = hoursOf(totals.watch_s);
  const counted = <CountUp to={hours} format={(n) => rounded(n, hours >= 10)} />;
  return (
    <p className="rc-hero-line">
      {tNode('pages.recap.hero_line', {
        hours: <strong>{tNode(`pages.recap.hours.${pluralOf(hours)}`, { count: counted })}</strong>,
        plays: <strong>{t('terms.play', { count: totals.plays })}</strong>,
        titles: <strong>{t('terms.title', { count: totals.distinct_items })}</strong>,
      })}
    </p>
  );
}

function Rank({ rank }: Pick<Recap, 'rank'>) {
  if (!rank?.position || rank.of <= 1) return null;
  const { position, of, share } = rank;
  return (
    <p className="rc-hero-rank mono">
      {t(share == null ? 'pages.recap.rank' : 'pages.recap.rank_share', { position, count: of, share: pct(share) })}
    </p>
  );
}

const FAN = 5;

/** The posters that filled the year, held like a hand of cards; fewer than three are no hand. */
function Fan({ recap }: { recap: Recap }) {
  const [missing, setMissing] = useState<string[]>([]);
  const posters = [...recap.top_series, ...recap.top_movies]
    .filter((title) => title.image_item_id)
    .sort((a, b) => b.watch_s - a.watch_s)
    .slice(0, FAN)
    .map((title) => title.image_item_id!);
  if (posters.length < 3) return null;

  return (
    <div className="rc-fan" aria-hidden="true">
      {posters.filter((id) => !missing.includes(id)).map((id) => (
        <img key={id} src={imgItem(id, 300)} alt="" decoding="async" onError={() => setMissing((all) => [...all, id])} />
      ))}
    </div>
  );
}
