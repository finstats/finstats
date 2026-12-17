// /users/:id/timeline: one person's watching as a trail, newest first, that goes on into the past as one scrolls.

import { useRef, useState } from 'react';
import { Button } from '@/components/ui/button';
import { ChipToggle } from '@/components/ui/chip';
import { EmptyState } from '@/components/ui/empty';
import { ErrorState } from '@/components/ui/error';
import { Icon } from '@/components/ui/icon';
import { PageHeader } from '@/components/ui/page-header';
import { Skeleton } from '@/components/ui/skeleton';
import { useEndless } from '@/components/endless';
import { PersonHeader } from '@/components/media';
import { api } from '@/lib/api';
import { DataView, useData } from '@/lib/data';
import { useTitle } from '@/lib/hooks';
import { t } from '@/lib/i18n';
import { isJellyfinId } from '@/lib/ids';
import { type PageProps, type Prefetch, replaceQuery } from '@/lib/router';
import { useKept } from '@/lib/use-kept';
import { type Stop, Trail } from './timeline/trail';
import { UserTabs } from './users';

interface Timeline {
  user: { id: string; name: string; has_image?: boolean };
  libraries?: Library[];
  stops: Stop[];
  /** Where the stops before these begin; nothing when these are the first there ever were. */
  next?: string | number | null;
}
interface Library { id: string; name: string }

/** The libraries in the address. None is all of them. */
const pickedOf = (query: URLSearchParams): string[] =>
  [...new Set((query.get('libraries') || '').split(',').filter(isJellyfinId))];

function loadTimeline(id: string, picked: string[], signal: AbortSignal, before?: Timeline['next']): Promise<Timeline> {
  return api.get(`/users/${encodeURIComponent(id)}/timeline`, { libraries: picked.join(','), before }, { signal });
}

export const prefetchTimeline: Prefetch = ({ params, query, signal }) =>
  [() => loadTimeline(params.id!, pickedOf(query), signal)];

export function TimelinePage({ params, query }: PageProps) {
  const id = params.id!;
  const [picked, setPicked] = useState(() => pickedOf(query));
  const view = useData((signal) => loadTimeline(id, picked, signal), [picked]);
  const known = useKept(view.data);
  useTitle(known ? t('pages.timeline.title_of', { name: known.user.name }) : t('pages.timeline.page_title'));

  const pick = (libraries: string[]) => {
    replaceQuery({ libraries: libraries.join(',') });
    setPicked(libraries);
  };

  return (
    <>
      <div>
        {!known && view.error
          ? <PageHeader title={t('pages.timeline.page_title')} />
          : <PersonHeader person={known?.user ?? { id }} sub={t('pages.timeline.sub')} />}
      </div>
      <UserTabs id={id} current="timeline" />
      <div>{known && <LibraryFilter libraries={known.libraries ?? []} picked={picked} onPick={pick} />}</div>
      <DataView view={view} skeleton={<TrailSkeleton />}>
        {(first) => (first.stops.length
          ? <GrowingTrail first={first} load={(before, signal) => loadTimeline(id, picked, signal, before)} />
          : <NoStops picked={picked.length > 0} />)}
      </DataView>
    </>
  );
}

interface LibraryFilterProps { libraries: Library[]; picked: string[]; onPick: (libraries: string[]) => void }

/** Each library on or off. Never none: switching the last one off shows them all again. */
function LibraryFilter({ libraries, picked, onPick }: LibraryFilterProps) {
  const last = useRef<HTMLButtonElement>(null);
  if (libraries.length < 2) return null;
  const all = libraries.map((library) => library.id);
  const on = picked.length ? all.filter((id) => picked.includes(id)) : all;

  const toggle = (id: string) => {
    const next = on.includes(id) ? on.filter((other) => other !== id) : [...on, id];
    onPick(next.length === all.length ? [] : next);
  };
  // It goes as it is pressed: a keyboard goes on from the chip beside it.
  const showAll = () => {
    onPick([]);
    last.current?.focus({ preventScroll: true });
  };
  return (
    <div className="filters trail-filter" role="group" aria-label={t('nav.libraries')}>
      <span className="trail-filter-label">{t('nav.libraries')}</span>
      {libraries.map(({ id, name }, i) => (
        <ChipToggle
          key={id}
          ref={i === libraries.length - 1 ? last : undefined}
          className="fui-chip--button"
          pressed={on.includes(id)}
          onChange={() => toggle(id)}
        >
          {on.includes(id) && <Icon name="check" size={12} />}
          {name}
        </ChipToggle>
      ))}
      {picked.length > 0 && (
        <Button variant="ghost" size="sm" onClick={showAll}>{t('pages.timeline.show_all')}</Button>
      )}
    </div>
  );
}

interface GrowingTrailProps {
  first: Timeline;
  load: (before: Timeline['next'], signal: AbortSignal) => Promise<Timeline>;
}

/** The trail, and at its foot the way further back. */
function GrowingTrail({ first, load }: GrowingTrailProps) {
  const { parts, busy, error, more, end } = useEndless(first, (parts) => {
    const before = parts.at(-1)!.next;
    return before ? (signal) => load(before, signal) : null;
  });
  const ended = !parts.at(-1)!.next;

  let foot = <Button aria-busy={busy || undefined} onClick={more}>{t('pages.timeline.show_older')}</Button>;
  if (error) foot = <ErrorState error={error} onRetry={more} />;
  else if (ended) foot = <p className="trail-end">{t('pages.timeline.history_starts')}</p>;

  return (
    <div>
      <Trail stops={parts.flatMap((part) => part.stops)} ended={ended} />
      <div ref={end} className="trail-foot">{foot}</div>
    </div>
  );
}

function NoStops({ picked }: { picked: boolean }) {
  return (
    <EmptyState title={t('pages.timeline.empty_title')}>
      {picked ? t('pages.timeline.empty_picked') : t('pages.timeline.empty_sub')}
    </EmptyState>
  );
}

function TrailSkeleton() {
  return (
    <div className="trail-sk">
      {[0, 1, 2, 3, 4, 5].map((i) => <Skeleton key={i} className="trail-sk-stop" />)}
    </div>
  );
}
