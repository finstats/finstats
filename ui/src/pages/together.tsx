// /together: who watches with whom, how much, and how that has changed. All of it is one answer, /api/stats/groups, which
// the cards on the dashboard and on profiles read too. The server scopes it: whoever may only see themselves is answered
// their own pairs, and nobody else's time alone.

import { Fragment } from 'react';
import { Card, ChartCard } from '@/components/ui/card';
import { type Column, PlainTable } from '@/components/ui/data-table';
import { EmptyState } from '@/components/ui/empty';
import { PageHeader } from '@/components/ui/page-header';
import { SkeletonCard, SkeletonTiles } from '@/components/ui/skeleton';
import { StatTile, StatTiles } from '@/components/ui/stat-tile';
import { TitlesList } from '@/components/cards';
import { ColumnsChart, ColumnsTable, TOGETHER } from '@/components/charts';
import { FilterBar } from '@/components/filters';
import { Avatar, Poster } from '@/components/media';
import { Nothing } from '@/components/nothing';
import { ShareBar } from '@/components/share-bar';
import { RelTime } from '@/components/time';
import { api } from '@/lib/api';
import { DataView, useData } from '@/lib/data';
import { compact, dateTime, duration, durationExact, episodeCode, num, pct } from '@/lib/format';
import { useTitle } from '@/lib/hooks';
import { t } from '@/lib/i18n';
import { daysIn, during, type Period } from '@/lib/period';
import { usePresetsAhead } from '@/lib/presets-ahead';
import type { PageProps, Prefetch } from '@/lib/router';
import { type Scope, scopeOf, useScope } from '@/lib/scope';
import { can } from '@/lib/state';
import type { Groups, Stamp } from '@/lib/types';

interface Member { user_id: string; user_name: string; has_image?: boolean }
interface Totals { together_s: number; sessions: number; people: number; share?: number | null }
interface Pair {
  members: Member[];
  sessions: number;
  together_s: number;
  last_at?: Stamp | null;
  top_title?: { id: string; name: string } | null;
}
interface Evening {
  members: Member[];
  item_id: string;
  item_name: string;
  series_name?: string | null;
  season_number?: number | null;
  episode_number?: number | null;
  image_item_id?: string | null;
  started_at: Stamp;
  together_s: number;
}
interface PersonShare extends Member { together_s: number; alone_s: number; share?: number | null }

/** `/api/stats/groups`, all of it. */
interface Company extends Pick<Groups, 'titles'> {
  period: Period;
  totals?: Totals | null;
  /** The same of the period before, where there is one to compare with. */
  previous?: Totals | null;
  bucket?: string;
  series?: { date: string; together_s?: number; alone_s?: number }[];
  pairs?: Pair[];
  recent?: Evening[];
  people?: PersonShare[];
}

/** With the range it is the answer to, which the tiles name while another is on its way. */
const loadTogether = async ({ period, userId }: Scope, signal: AbortSignal): Promise<Company> =>
  ({ ...await api.get('/stats/groups', { ...during(period), user_id: userId }, { signal }), period });

export const prefetchTogether: Prefetch = ({ query, signal }) => [() => loadTogether(scopeOf(query), signal)];

export function TogetherPage({ query }: PageProps) {
  useTitle(t('nav.together'));
  const scope = useScope(query);
  const view = useData((signal) => loadTogether(scope, signal), [scope.period, scope.userId]);
  usePresetsAhead(
    { settled: !!view.data, shown: scope.period, of: scope.userId },
    (days, signal) => loadTogether({ ...scope, period: days }, signal),
  );

  return (
    <>
      <PageHeader title={t('nav.together')} sub={t('pages.together.sub')} />
      <FilterBar {...scope} />
      <DataView view={view} className="stack" skeleton={<TogetherSkeleton />}>
        {(company) => (company.totals?.sessions ? (
          <>
            <Tiles totals={company.totals} previous={company.previous} period={company.period} />
            <OverTime company={company} />
            <PairsCard pairs={company.pairs} />
            <div className="grid-2">
              {!!company.titles?.length && (
                <Card title={t('pages.together.most_title')}><TitlesList titles={company.titles} count={8} /></Card>
              )}
              {can('see_everyone') && <PeopleCard people={company.people} />}
            </div>
            <EveningsCard evenings={company.recent} />
          </>
        ) : <EmptyState title={t('pages.together.empty_title')}>{t('pages.together.empty_body')}</EmptyState>)}
      </DataView>
    </>
  );
}

function Tiles({ totals, previous, period }: { totals: Totals; previous: Company['previous']; period: Period }) {
  const everyone = can('see_everyone');
  // Whoever may only see themselves is answered their own company: the people in it are those they were with.
  const peopleIn = ({ people }: Totals) => (everyone ? people : Math.max(0, (people || 1) - 1));
  const days = daysIn(period);
  const vsLabel = days > 0 ? t('pages.together.vs_previous', { count: days }) : '';
  const counted = (count: number) => ({ value: compact(count), title: num(count), current: count });

  return (
    <StatTiles>
      <StatTile
        label={t('pages.together.time_together')}
        value={duration(totals.together_s)}
        title={durationExact(totals.together_s)}
        current={totals.together_s}
        previous={previous?.together_s}
        vsLabel={vsLabel}
      />
      <StatTile
        label={t('pages.together.evenings')}
        {...counted(totals.sessions)}
        previous={previous?.sessions}
        vsLabel={vsLabel}
      />
      <StatTile
        label={everyone ? t('pages.together.people') : t('pages.together.watched_with')}
        {...counted(peopleIn(totals))}
        previous={previous && peopleIn(previous)}
        vsLabel={vsLabel}
      />
      <StatTile
        label={t('pages.together.share_of_watch_time')}
        value={pct(totals.share)}
        current={totals.share}
        previous={previous?.share}
        vsLabel={vsLabel}
        hint={t('pages.together.spent_in_company')}
      />
    </StatTiles>
  );
}

function OverTime({ company: { bucket, series = [] } }: { company: Company }) {
  const daily = series.map(({ date, together_s = 0, alone_s = 0 }) => ({
    date,
    plays: 0,
    watch_s: together_s + alone_s,
    by_type: { together: [0, together_s] as [number, number], alone: [0, alone_s] as [number, number] },
  }));
  return (
    <ChartCard
      title={t('pages.together.over_time_title')}
      sub={bucket === 'week' ? t('pages.together.over_time_sub_week') : t('pages.together.over_time_sub_day')}
      chart={<ColumnsChart daily={daily} bucket={bucket} metric="watch_s" series={TOGETHER} />}
      table={<ColumnsTable daily={daily} bucket={bucket} series={TOGETHER} />}
    />
  );
}

function PairsCard({ pairs = [] }: Pick<Company, 'pairs'>) {
  if (!pairs.length) return null;
  return (
    <Card flush title={t('pages.together.pairs_title')} sub={t('pages.together.pairs_sub')}>
      <PlainTable
        className="pairs"
        rows={pairs}
        rowKey={(pair) => pair.members.map((member) => member.user_id).join()}
        columns={[
          {
            key: 'pair',
            header: t('pages.together.pair'),
            cell: (pair) => <MembersCell members={pair.members} between=" + " />,
          },
          {
            key: 'evenings',
            header: t('pages.together.evenings'),
            align: 'right',
            className: 'mono',
            cell: (pair) => num(pair.sessions),
          },
          {
            key: 'time',
            header: t('pages.together.time_together'),
            align: 'right',
            className: 'mono',
            value: (pair) => pair.together_s,
            cellProps: (pair) => ({ title: durationExact(pair.together_s) }),
            cell: (pair) => duration(pair.together_s),
          },
          { key: 'last', header: t('pages.together.last'), cell: (pair) => <RelTime at={pair.last_at} /> },
          {
            key: 'most',
            header: t('pages.together.watches_most'),
            cell: ({ top_title: title }) => (title ? <a href={`/items/${title.id}`}>{title.name}</a> : <Nothing />),
          },
        ]}
      />
    </Card>
  );
}

/** How much of each person's watch time was in company. Of one person it says nothing the tiles do not. */
function PeopleCard({ people = [] }: Pick<Company, 'people'>) {
  if (people.length < 2) return null;
  return (
    <Card flush title={t('pages.together.people_title')} sub={t('pages.together.people_sub')}>
      <PlainTable
        className="shares"
        rows={people}
        rowKey={(person) => person.user_id}
        columns={[
          {
            key: 'person',
            header: t('pages.together.person'),
            cell: (person) => (
              <span className="user-cell">
                <Avatar id={person.user_id} name={person.user_name} size={24} hasImage={person.has_image} />
                <a href={`/users/${person.user_id}`}>{person.user_name}</a>
              </span>
            ),
          },
          {
            key: 'bar',
            header: <span className="sr-only">{t('pages.together.share')}</span>,
            sort: false,
            className: 'bucket-bar',
            cell: (person) => <ShareBar share={person.share} />,
          },
          numeric('together', t('nav.together'), (person) => person.together_s, duration),
          numeric('alone', t('pages.together.alone'), (person) => person.alone_s, duration),
          numeric('share', t('pages.together.share'), (person) => person.share, pct),
        ]}
      />
    </Card>
  );
}

/** A column of figures, sorted by the exact one. */
const numeric = (
  key: string,
  header: string,
  value: (person: PersonShare) => number | null | undefined,
  write: (value: number | null | undefined) => string,
): Column<PersonShare> => ({
  key,
  header,
  value,
  align: 'right',
  className: 'mono',
  cell: (person) => write(value(person)),
});

function EveningsCard({ evenings = [] }: { evenings: Evening[] | undefined }) {
  if (!evenings.length) return null;
  return (
    <Card flush title={t('pages.together.recent_title')}>
      <PlainTable
        className="evenings"
        rows={evenings}
        rowKey={(evening) => `${evening.started_at}:${evening.item_id}`}
        columns={[
          { key: 'title', header: t('plays_table.title'), cell: (evening) => <EveningTitle evening={evening} /> },
          {
            key: 'people',
            header: t('pages.together.people'),
            cell: (evening) => <MembersCell members={evening.members} between=", " />,
          },
          {
            key: 'when',
            header: t('plays_table.when'),
            value: (evening) => evening.started_at,
            cellProps: (evening) => ({ title: dateTime(evening.started_at) }),
            cell: (evening) => <RelTime at={evening.started_at} />,
          },
          {
            key: 'time',
            header: t('pages.together.time_together'),
            align: 'right',
            className: 'mono',
            value: (evening) => evening.together_s,
            cell: (evening) => duration(evening.together_s),
          },
        ]}
      />
    </Card>
  );
}

function EveningTitle({ evening }: { evening: Evening }) {
  const name = evening.series_name || evening.item_name;
  const code = episodeCode(evening.season_number, evening.episode_number);
  return (
    <span className="title-cell">
      <Poster id={evening.image_item_id} name={name} size="sm" />
      <span>
        <a href={`/items/${evening.item_id}`}>{name}</a>
        {code && <span className="cell-sub mono">{`${code} · ${evening.item_name}`}</span>}
      </span>
    </span>
  );
}

/** Their pictures, then their names. */
function MembersCell({ members, between }: { members: Member[]; between: string }) {
  return (
    <span className="pair-cell">
      <span className="faces">
        {members.map((member) => (
          <Avatar
            key={member.user_id}
            id={member.user_id}
            name={member.user_name}
            size={22}
            hasImage={member.has_image}
          />
        ))}
      </span>
      <span>
        {members.map((member, i) => (
          <Fragment key={member.user_id}>
            {i > 0 && between}
            <a href={`/users/${member.user_id}`}>{member.user_name}</a>
          </Fragment>
        ))}
      </span>
    </span>
  );
}

function TogetherSkeleton() {
  return (
    <>
      <SkeletonTiles />
      <SkeletonCard height={232} />
      <SkeletonCard rows={5} />
    </>
  );
}
