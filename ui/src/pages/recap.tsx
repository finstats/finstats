// Recap: the year in review. The one loud page in an otherwise quiet app. It opens on the year "replayed" as a waveform, a
// bar per week, beside the posters that filled it; then one idea per chapter (recap/chapter.tsx), and it ends the way
// films do: with the credits. "Play your year" is the same year full screen, one scene at a time (recap/story.tsx).

import { Fragment, type ReactNode, type RefObject, useEffect, useRef, useState } from 'react';
import { Button } from '@/components/ui/button';
import { Combobox, type ComboboxOption } from '@/components/ui/combobox';
import { EmptyState } from '@/components/ui/empty';
import { Icon } from '@/components/ui/icon';
import { Segmented } from '@/components/ui/segmented';
import { SkeletonBlock, SkeletonLine } from '@/components/ui/skeleton';
import { cn } from '@/finui/cn';
import { api } from '@/lib/api';
import { DataView, useData } from '@/lib/data';
import { useSignal, useTitle } from '@/lib/hooks';
import { t } from '@/lib/i18n';
import { type PageProps, type Prefetch, replaceQuery } from '@/lib/router';
import { isAdmin, me, userList } from '@/lib/state';
import { openCards, params, type Wanted } from '@/recap/cards';
import { Asked } from '@/recap/chapters/asked';
import { Clients } from '@/recap/chapters/clients';
import { Credits } from '@/recap/chapters/credits';
import { Days } from '@/recap/chapters/days';
import { Discovery } from '@/recap/chapters/discovery';
import { Finished } from '@/recap/chapters/finished';
import { Genres } from '@/recap/chapters/genres';
import { Hero } from '@/recap/chapters/hero';
import { Numbers } from '@/recap/chapters/numbers';
import { People } from '@/recap/chapters/people';
import { Persona } from '@/recap/chapters/persona';
import { Records } from '@/recap/chapters/records';
import { Rhythm } from '@/recap/chapters/rhythm';
import { TopMovies, TopShows, TopTracks } from '@/recap/chapters/titles';
import { Together } from '@/recap/chapters/together';
import { Versus } from '@/recap/chapters/versus';
import { reveals } from '@/recap/reveal';
import { playStory } from '@/recap/story';
import type { Recap } from '@/recap/types';
import { periodOf, useYear, voiceOf, YearProvider } from '@/recap/year';

const loadRecap = (wanted: Wanted, signal: AbortSignal): Promise<Recap> => api.get('/recap', params(wanted), { signal });

/** What an address asks for. No year is the one that is ready; only an administrator opens another person's, or the
 *  server's. */
function readWanted(query: URLSearchParams): Wanted {
  const year = query.get('year') ?? '';
  return {
    year: /^(\d{4}|last12)$/.test(year) ? year : '',
    user: (isAdmin() && query.get('user')) || '',
    scope: isAdmin() && query.get('scope') === 'server' ? 'server' : '',
  };
}

export const prefetchRecap: Prefetch = ({ query, signal }) => [() => loadRecap(readWanted(query), signal)];

export function RecapPage({ query }: PageProps) {
  const [wanted, setWanted] = useState(() => readWanted(query));
  const view = useData((signal) => loadRecap(wanted, signal), [wanted]);
  const recap = view.data;
  useTitle(recap ? t('pages.recap.title_period', { period: periodOf(recap) }) : t('nav.recap'));

  function want(change: Partial<Wanted>) {
    const next = { ...wanted, ...change };
    setWanted(next);
    replaceQuery({ year: next.year, user: next.scope ? '' : next.user, scope: next.scope });
  }

  // The year on screen, also where none was asked for.
  const year = wanted.year || String(recap?.year ?? '');
  const byKeyboard = useRef(false);
  const picker = recap && (
    <YearPicker
      years={recap.years}
      value={year}
      takesFocus={byKeyboard}
      onChange={(chosen) => {
        byKeyboard.current = !!document.activeElement?.matches(':focus-visible');
        want({ year: chosen });
      }}
    />
  );

  return (
    <>
      <h1 className="sr-only">{t('nav.recap')}</h1>
      {isAdmin() && (
        <div className="rc-top-row">
          <div className="filters rc-controls">
            <div className="rc-scope">
              <Segmented
                label={t('pages.recap.whose_year')}
                value={wanted.scope || 'user'}
                options={[{ value: 'user', label: t('pages.recap.a_person') }, { value: 'server', label: t('nav.server') }]}
                onChange={(scope) => want({ year, scope: scope === 'server' ? scope : '' })}
              />
            </div>
            {!wanted.scope && <PersonPicker value={wanted.user} onChange={(user) => want({ user, year: '' })} />}
          </div>
        </div>
      )}
      <DataView view={view} skeleton={<RecapSkeleton />} className={cn('rc-story', recap && reveals() && 'rc-anim')}>
        {(recap) => (
          <YearProvider value={{ recap, voice: voiceOf(recap, me()) }}>
            {recap.empty || !recap.totals.plays
              ? <EmptyYear picker={picker} />
              : <YearInReview picker={picker} onShare={() => openCards(recap, wanted)} />}
          </YearProvider>
        )}
      </DataView>
    </>
  );
}

function YearInReview({ picker, onShare }: { picker: ReactNode; onShare: () => void }) {
  const { recap } = useYear();
  return (
    <>
      <Hero picker={picker} actions={<YearButtons onShare={onShare} />} />
      {/* Another year, or somebody else's, is read from the start: its chapters arrive anew. */}
      <Fragment key={`${recap.scope.kind}/${recap.scope.user_id}/${recap.year}`}>
        <Numbers />
        <TopShows />
        <TopMovies />
        <TopTracks />
        <Genres />
        <People />
        <Persona />
        <Rhythm />
        <Days />
        <Records />
        <Discovery />
        <Together />
        <Finished />
        <Asked />
        <Versus />
        <Clients />
        <Credits />
      </Fragment>
    </>
  );
}

function YearButtons({ onShare }: { onShare: () => void }) {
  const { recap, voice } = useYear();
  const plays = !!recap.play && recap.play.shows.length + recap.play.movies.length > 0;
  const shares = !!recap.story?.length;
  if (!plays && !shares) return null;

  return (
    <span className="rc-hero-buttons">
      {plays && (
        <Button variant="primary" className="rc-play" onClick={() => playStory({ recap, voice })}>
          <Icon name="play" size={14} />
          {recap.year === 'last12'
            ? t(`pages.recap.play.play_button_last12.${voice.form}`, { name: voice.who })
            : t(`pages.recap.play.play_button.${voice.form}`, { name: voice.who, year: String(recap.year) })}
        </Button>
      )}
      {shares && (
        <Button className="rc-share" onClick={onShare}>
          <Icon name="share" size={14} />
          {t('pages.recap.share')}
        </Button>
      )}
    </span>
  );
}

function EmptyYear({ picker }: { picker: ReactNode }) {
  const { recap, voice } = useYear();
  const nothing = recap.year === 'last12'
    ? t('pages.recap.empty_last12')
    : t('pages.recap.empty_period', { period: periodOf(recap) });
  return (
    <>
      <div className="rc-empty-picker">{picker}</div>
      <EmptyState title={nothing}>
        {t(`pages.recap.empty_sub.${voice.form}`, { name: voice.who })}
      </EmptyState>
    </>
  );
}

interface YearPickerProps {
  years: number[];
  value: string;
  onChange: (year: string) => void;
  /** An empty year has its picker in another place than one with a story: a new picker takes over the keyboard from the
   *  old one, if the year was chosen with it. */
  takesFocus: RefObject<boolean>;
}

function YearPicker({ years, value, onChange, takesFocus }: YearPickerProps) {
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (takesFocus.current) box.current!.querySelector<HTMLElement>('[aria-checked="true"]')?.focus({ preventScroll: true });
  }, []);

  // An address may ask for a year nothing was played in.
  const all = [...new Set([...years.map(String), ...(/^\d{4}$/.test(value) ? [value] : [])])].sort();
  const options = [...all.map((year) => ({ value: year, label: year })), { value: 'last12', label: t('pages.recap.last_12_months') }];
  return (
    <div ref={box} className="rc-years">
      <Segmented label={t('pages.recap.period')} value={value} options={options} onChange={onChange} />
    </div>
  );
}

/** Whose recap an administrator reads: their own, or one other person's. */
function PersonPicker({ value, onChange }: { value: string; onChange: (id: string) => void }) {
  const signal = useSignal();
  const [others, setOthers] = useState<ComboboxOption[]>();
  useEffect(() => {
    userList(signal).then(
      (people) => setOthers(people.filter(({ id }) => id !== me().id).map(({ id, name }) => ({ value: id, label: name }))),
      () => {},   // without the list there is still one's own
    );
  }, []);
  return (
    <Combobox
      label={t('pages.recap.whose_recap')}
      allLabel={t('pages.recap.my_recap')}
      placeholder={t('pages.recap.my_recap')}
      options={others}
      value={value}
      onChange={onChange}
    />
  );
}

function RecapSkeleton() {
  const chapter = (
    <div className="rc-chapter is-in">
      <SkeletonLine width="120px" />
      <SkeletonLine width="min(80%, 380px)" height={30} />
      <SkeletonBlock height={220} />
    </div>
  );
  return (
    <>
      <div className="rc-hero rc-sk">
        <div className="rc-hero-text">
          <SkeletonLine width="120px" />
          <SkeletonLine width="min(80%, 520px)" height={64} />
          <SkeletonLine width="min(90%, 360px)" height={16} />
          <SkeletonBlock />
        </div>
      </div>
      {chapter}
      {chapter}
    </>
  );
}

const DECEMBER = 11, JANUARY = 0;

/** On the dashboard, in December and January only: the way to the year that is ending or has just ended. */
export function RecapBanner() {
  const now = new Date(), month = now.getMonth();
  if (month !== DECEMBER && month !== JANUARY) return null;

  const year = String(month === DECEMBER ? now.getFullYear() : now.getFullYear() - 1);
  return (
    <a className="recap-banner" href={`/recap?year=${year}`}>
      <Icon name="recap" size={15} />
      <span>{t('pages.recap.banner', { year })}</span>
      <Icon name="chevronRight" size={14} className="recap-banner-go" />
    </a>
  );
}
