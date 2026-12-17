import { Button } from '@/components/ui/button';
import { Icon } from '@/components/ui/icon';
import { Accent, Eyebrow } from '@/recap/chapter';
import { useReveal } from '@/recap/reveal';
import type { Recap } from '@/recap/types';
import { periodOf, useYear } from '@/recap/year';
import { cn } from '@/finui/cn';
import { duration } from '@/lib/format';
import { t, tNode } from '@/lib/i18n';

/** The end, the way films end: the year's credits. */
export function Credits() {
  const { recap, voice } = useYear();
  const { ref, shown } = useReveal<HTMLElement>();
  const person = recap.scope.user_id;

  return (
    <section
      ref={ref}
      className={cn('rc-credits rc-reveal', shown && 'is-in')}
      id="rc-outro"
      aria-label={t('pages.recap.credits')}
    >
      <Eyebrow icon="film">{t('pages.recap.roll_credits')}</Eyebrow>
      <h2 className="rc-title">
        {recap.year === 'last12'
          ? tNode('pages.recap.that_was_last12', { months: <Accent>{t('pages.recap.twelve_months')}</Accent> })
          : tNode('pages.recap.that_was', { year: <Accent>{periodOf(recap)}</Accent> })}
      </h2>
      <dl className="rc-credits-list">
        {creditsOf(recap).map(([role, names], i) => (
          <div key={role} className="rc-credit" style={{ '--i': i }}>
            <dt>{role}</dt>
            <dd>{names.map((name) => <span key={name}>{name}</span>)}</dd>
          </div>
        ))}
      </dl>
      <p className="rc-credits-line">{t(`pages.recap.outro_line.${voice.form}`, { name: voice.who })}</p>
      <div className="rc-outro-links">
        <Button href="/activity">
          <Icon name="activity" size={14} />
          {t('pages.recap.see_activity')}
        </Button>
        {person && (
          <Button variant="ghost" href={`/users/${person}`}>
            <Icon name="user" size={14} />
            {t(`pages.recap.profile.${voice.form}`, { name: voice.who })}
          </Button>
        )}
      </div>
    </section>
  );
}

/** Each part, and who or what had it; a part nobody had is not in the credits. */
function creditsOf(recap: Recap): [role: string, names: string[]][] {
  const first = (rows: { name?: string | null }[] | undefined, count: number) =>
    (rows ?? []).slice(0, count).flatMap((row) => row.name || []);
  const credits: [string, string[]][] = [
    [t('pages.recap.credit.starring'), first(recap.top_series, 3)],
    [t('pages.recap.credit.feature'), first(recap.top_movies, 1)],
    [t('pages.recap.credit.with'), first(recap.people.actors, 2)],
    [t('pages.recap.credit.directed'), first(recap.people.directors, 1)],
    [t('pages.recap.credit.soundtrack'), first(recap.top_tracks, 1)],
    [t('pages.recap.credit.genre'), first(recap.top_genres, 1)],
    [t('pages.recap.credit.screened'), first(recap.clients, 1)],
    [t('pages.recap.credit.running'), recap.totals.watch_s ? [duration(recap.totals.watch_s)] : []],
  ];
  return credits.filter(([, names]) => names.length);
}
