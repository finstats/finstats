// Pipeline → Upcoming: what airs or comes out, day by day.

import { useState } from 'react';
import { StickyFilters, UserPicker } from '@/components/filters';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { EmptyState } from '@/components/ui/empty';
import { Icon } from '@/components/ui/icon';
import { Segmented } from '@/components/ui/segmented';
import { SkeletonCard } from '@/components/ui/skeleton';
import { Agenda, loadUpcoming, type UpcomingEntry } from '@/components/upcoming';
import { qs } from '@/lib/api';
import { DataView, useData } from '@/lib/data';
import { NO_COUNT_YET } from '@/lib/filters';
import { t, tNode } from '@/lib/i18n';
import { type Prefetch, replaceQuery } from '@/lib/router';
import { can } from '@/lib/state';
import { store } from '@/lib/store';

const DAYS_KEY = 'finstats.upcomingDays';
const SPANS = [7, 14, 30, 90].map((value) => ({ value, label: t('pages.pipeline.days', { count: value }) }));

interface Filters {
  days: number;
  userId: string;
  /** Only what the person picked follows; with nobody picked, the reader. */
  mine: boolean;
}

function filtersOf(query: URLSearchParams): Filters {
  const asked = Number(query.get('days'));
  return {
    days: SPANS.some((span) => span.value === asked) ? asked : Number(store.get(DAYS_KEY)) || 14,
    userId: can('see_everyone') ? query.get('user_id') || '' : '',
    mine: query.get('mine') === '1',
  };
}

export const prefetchUpcoming: Prefetch = ({ query, signal }) => [() => loadUpcoming(filtersOf(query), signal)];

export function UpcomingTab({ query }: { query: URLSearchParams }) {
  const [filters, setFilters] = useState(() => filtersOf(query));
  const { days, userId, mine } = filters;
  const view = useData((signal) => loadUpcoming(filters, signal), [filters]);

  function change(changed: Partial<Filters>) {
    const next = { ...filters, ...changed };
    setFilters(next);
    replaceQuery({ tab: 'upcoming', days: next.days, user_id: next.userId, mine: next.mine ? '1' : '' });
  }
  function look(ahead: number) {
    store.set(DAYS_KEY, String(ahead));
    change({ days: ahead });
  }

  return (
    <>
      <StickyFilters>
        <Segmented label={t('pages.pipeline.how_far_ahead')} value={days} options={SPANS} onChange={look} />
        {can('see_everyone') && <UserPicker value={userId} onChange={(id) => change({ userId: id })} />}
        <Segmented
          size="sm"
          label={t('pages.pipeline.which_titles')}
          value={mine ? 'mine' : 'all'}
          options={[
            { value: 'all', label: t('pages.pipeline.everything') },
            { value: 'mine', label: userId ? t('pages.pipeline.only_theirs') : t('pages.pipeline.only_mine') },
          ]}
          onChange={(which) => change({ mine: which === 'mine' })}
        />
        <ExportLink {...filters} />
      </StickyFilters>
      <p className="fui-field__help upcoming-export-help">
        {tNode('pages.pipeline.export_help', {
          link: <a href="/settings/keys">{`${t('nav.settings')} → ${t('settings.sections.keys.label')}`}</a>,
        })}
      </p>
      <p className="result-count" aria-live="polite">{view.data ? countText(view.data.entries) : NO_COUNT_YET}</p>
      <DataView view={view} className="stack" skeleton={<><SkeletonCard rows={4} /><SkeletonCard rows={3} /></>}>
        {({ entries }) => entries.length
          ? <Card className="card-agenda"><Agenda entries={entries} people={can('see_everyone')} watch /></Card>
          : <NothingUpcoming mine={mine} />}
      </DataView>
    </>
  );
}

/** What this list is, as a file to import once: the page's own filters, read by its own route (behind the session). */
function ExportLink({ days, userId, mine }: Filters) {
  const href = '/api/upcoming.ics' + qs({ days, user_id: userId, mine: mine ? 'true' : '' });
  return (
    <Button variant="ghost" size="sm" href={href} download="finstats-upcoming.ics">
      <Icon name="download" size={14} />
      {t('pages.pipeline.export_ics')}
    </Button>
  );
}

function countText(entries: UpcomingEntry[]): string {
  if (!entries.length) return '';
  const episodes = entries.filter((entry) => entry.kind === 'episode').length;
  const films = entries.length - episodes;
  return `${t('terms.episode', { count: episodes })} · ${t('pages.pipeline.film_releases', { count: films })}`;
}

function NothingUpcoming({ mine }: { mine: boolean }) {
  if (mine) {
    return (
      <EmptyState title={t('pages.pipeline.upcoming_empty_mine')}>{t('pages.pipeline.upcoming_empty_mine_sub')}</EmptyState>
    );
  }
  return <EmptyState title={t('pages.pipeline.upcoming_empty')}>{t('pages.pipeline.upcoming_empty_sub')}</EmptyState>;
}
