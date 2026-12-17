// Pipeline → Requests: what people asked Seerr for, how long it took to arrive, and whether anybody watched it.

import { SimpleColumns, SimpleColumnsTable } from '@/components/charts';
import { StickyFilters, UserPicker } from '@/components/filters';
import { Avatar } from '@/components/media';
import { Nothing } from '@/components/nothing';
import { Paged } from '@/components/paged';
import { SearchField } from '@/components/search-field';
import { Status, type StatusProps } from '@/components/ui/badge';
import { Card, ChartCard } from '@/components/ui/card';
import { DataTable } from '@/components/ui/data-table';
import { EmptyState } from '@/components/ui/empty';
import { Segmented } from '@/components/ui/segmented';
import { SkeletonCard, SkeletonTiles } from '@/components/ui/skeleton';
import { StatTile, StatTiles } from '@/components/ui/stat-tile';
import { type ArrPoster, UpcomingPoster } from '@/components/upcoming';
import { api } from '@/lib/api';
import { DataView, useData } from '@/lib/data';
import { type ListFilters, listFiltersOf, useFilters } from '@/lib/filters';
import { dateTime, duration, num, pct, relTime } from '@/lib/format';
import { lang, t } from '@/lib/i18n';
import type { Prefetch } from '@/lib/router';
import { can } from '@/lib/state';
import type { Stamp } from '@/lib/types';
import { tenth } from '@/pages/pipeline/figures';

interface Request {
  id: string;
  title?: string | null;
  media_type: 'movie' | 'tv';
  year?: number | null;
  is_4k?: boolean;
  /** Of a show; none is every season. */
  seasons?: number[] | null;
  /** Once it is in the library. */
  item_id?: string | null;
  poster?: ArrPoster | null;
  /** Nobody in Jellyfin when Seerr's user is not linked to one. */
  user_id?: string | null;
  user_name?: string | null;
  has_image?: boolean;
  state: string;
  requested_at: Stamp;
  available_at?: Stamp | null;
  arrived_after_s?: number | null;
  /** By whoever asked for it. */
  watched?: boolean;
  watched_by_anyone?: boolean;
}

interface Person { user_id?: string | null; user_name: string; requests: number; arrived: number; watched: number }

/** `/api/requests/summary`. */
interface Summary {
  totals?: {
    titles?: number;
    requests?: number;
    open?: number;
    arrived?: number;
    watched?: number;
    watched_by_anyone?: number | null;
  };
  median_arrive_s?: number | null;
  /** One a month, 'YYYY-MM'. */
  trend?: { month: string; arrived: number; median_s?: number | null }[];
  never_played?: Request[];
  people?: Person[];
}
interface RequestList { rows: Request[]; page: number; per_page: number; total: number }

const PER_PAGE = 25;

const STATUSES = [
  { value: '', label: t('pages.pipeline.status.all') },
  { value: 'open', label: t('pages.pipeline.status.open') },
  { value: 'arrived', label: t('pages.pipeline.status.arrived') },
  { value: 'declined', label: t('pages.pipeline.status.declined') },
];

interface Filters extends ListFilters { status: string; userId: string; q: string }

const filtersOf = (query: URLSearchParams): Filters => ({
  status: STATUSES.find((status) => status.value === query.get('status'))?.value ?? '',
  userId: can('see_everyone') ? query.get('user_id') || '' : '',
  q: query.get('q') || '',
  ...listFiltersOf(query),
});
const inAddress = ({ status, userId, q, sort, dir }: Filters) => ({ tab: 'requests', status, user_id: userId, q, sort, dir });

/** The answer carries whether it is narrowed: while another is on its way, what is on screen is still the one before. */
async function loadRequests({ status, userId, q, sort, dir, page }: Filters, signal?: AbortSignal) {
  const [list, summary]: [RequestList, Summary] = await Promise.all([
    api.get('/requests', { status, user_id: userId, q, sort, dir, page, per_page: PER_PAGE }, { signal }),
    api.get('/requests/summary', { user_id: userId }, { signal }),
  ]);
  return { list, summary, filtered: !!(q || status || userId) };
}

export const prefetchRequests: Prefetch = ({ query, signal }) => [() => loadRequests(filtersOf(query), signal)];

export function RequestsTab({ query }: { query: URLSearchParams }) {
  const { filters, change, toPage } = useFilters(filtersOf(query), inAddress);
  const view = useData((signal) => loadRequests(filters, signal), [filters]);

  return (
    <>
      <StickyFilters>
        <Segmented
          label={t('pages.pipeline.which_requests')}
          value={filters.status}
          options={STATUSES}
          onChange={(status) => change({ status })}
        />
        {can('see_everyone') && <UserPicker value={filters.userId} onChange={(userId) => change({ userId })} />}
        <SearchField
          value={filters.q}
          onSearch={(q) => change({ q })}
          label={t('pages.pipeline.search_aria')}
          placeholder={t('pages.pipeline.search_placeholder')}
        />
      </StickyFilters>
      <DataView view={view} className="stack" skeleton={<RequestsSkeleton />}>
        {({ list, summary, filtered }) => (
          <>
            <Figures summary={summary} />
            <WaitTrend trend={summary.trend ?? []} />
            <Card flush>
              <Paged
                shown={list.rows.length}
                page={list.page}
                perPage={list.per_page}
                total={list.total}
                onPage={toPage}
                empty={
                  <EmptyState title={filtered ? t('pages.pipeline.requests_empty_filtered') : t('pages.pipeline.requests_empty')}>
                    {t('pages.pipeline.requests_empty_sub')}
                  </EmptyState>
                }
              >
                <RequestsTable requests={list.rows} order={filters} onOrder={change} />
              </Paged>
            </Card>
            <NeverPlayed requests={summary.never_played ?? []} />
            <People people={summary.people ?? []} />
          </>
        )}
      </DataView>
    </>
  );
}

function RequestsSkeleton() {
  return (
    <>
      <SkeletonTiles />
      <SkeletonCard height={227} />
      <SkeletonCard rows={5} title={false} />
    </>
  );
}

function Figures({ summary: { totals = {}, median_arrive_s: median } }: { summary: Summary }) {
  const { titles, requests = 0, open = 0, arrived = 0 } = totals;
  const watched = (can('see_everyone') ? totals.watched_by_anyone : null) ?? totals.watched ?? 0;
  return (
    <StatTiles>
      <StatTile
        label={t('pages.pipeline.tile.titles')}
        value={num(titles)}
        hint={requests !== titles && t('pages.pipeline.tile.requests_in_all', { count: requests })}
      />
      <StatTile
        label={t('pages.pipeline.tile.waiting')}
        value={num(open)}
        hint={open ? t('pages.pipeline.tile.not_here_yet') : t('pages.pipeline.tile.nothing_outstanding')}
      />
      <StatTile
        label={t('pages.pipeline.tile.typical_wait')}
        value={median == null ? '–' : duration(median)}
        hint={t('pages.pipeline.tile.typical_wait_hint')}
      />
      <StatTile
        label={t('pages.pipeline.tile.watched_after')}
        value={arrived ? pct(watched / arrived) : '–'}
        hint={t('pages.pipeline.tile.watched_after_hint', { watched, arrived })}
      />
    </StatTiles>
  );
}

const monthShort = new Intl.DateTimeFormat(lang(), { month: 'short' });
const monthLong = new Intl.DateTimeFormat(lang(), { month: 'long', year: 'numeric' });

/** How long a title took to arrive, month by month. */
function WaitTrend({ trend }: { trend: NonNullable<Summary['trend']> }) {
  const months = trend.filter((month) => month.median_s != null).map(({ month, arrived, median_s }) => {
    const day = new Date(`${month}-02T00:00:00`);
    return {
      label: monthShort.format(day),
      title: `${monthLong.format(day)} · ${t('terms.title', { count: arrived })}`,
      value: Math.round((median_s! / 3600) * 10) / 10,
    };
  });
  if (months.length < 2) return null;

  return (
    <ChartCard
      title={t('pages.pipeline.trend.title')}
      sub={t('pages.pipeline.trend.sub')}
      chart={
        <SimpleColumns
          rows={months}
          unit={(count) => t('pages.pipeline.trend.hours', { count })}
          ariaLabel={t('pages.pipeline.trend.aria')}
        />
      }
      table={
        <SimpleColumnsTable
          rows={months}
          head={[t('pages.pipeline.trend.month'), t('pages.pipeline.trend.hours_to_arrive')]}
          write={tenth}
        />
      }
    />
  );
}

// ---------------------------------------------------------------- the list

interface RequestsTableProps {
  requests: Request[];
  order: ListFilters;
  onOrder: (changed: Partial<ListFilters>) => void;
}

function RequestsTable({ requests, order, onOrder }: RequestsTableProps) {
  const everyone = can('see_everyone');
  return (
    <DataTable
      className="requests"
      rows={requests}
      rowKey={(request) => request.id}
      server={{ key: order.sort, dir: order.dir, onSort: (sort, dir) => onOrder({ sort, dir }) }}
      columns={[
        { key: 'title', header: t('pages.pipeline.col.title'), cell: (request) => <RequestTitle request={request} /> },
        everyone && { key: 'user', header: t('pages.pipeline.col.asked_by'), cell: (request) => <AskedBy request={request} /> },
        {
          key: 'when',
          header: t('pages.pipeline.col.asked'),
          sort: 'desc',
          className: 'mono nowrap',
          cellProps: (request) => ({ title: dateTime(request.requested_at) }),
          cell: (request) => relTime(request.requested_at),
        },
        { key: 'state', header: t('pages.pipeline.col.state'), cell: (request) => <RequestState state={request.state} /> },
        {
          key: 'arrived',
          header: t('pages.pipeline.col.took'),
          className: 'mono nowrap',
          cell: ({ arrived_after_s: took }) => (took == null ? <Nothing /> : duration(took)),
        },
        { key: 'watched', header: t('pages.pipeline.col.watched'), cell: (request) => <Watched request={request} /> },
      ]}
    />
  );
}

/** What a request for a show is about: "Season 2", "Seasons 1–3", "Every season". */
function seasonsText(seasons: number[]): string {
  const first = seasons[0], last = seasons[seasons.length - 1];
  if (first === undefined || last === undefined) return t('pages.pipeline.seasons.every');
  if (seasons.length === 1) return t('pages.pipeline.seasons.one', { season: first });
  const inARow = seasons.every((season, i) => season === first + i);
  return inARow ? t('pages.pipeline.seasons.run', { first, last }) : t('terms.season', { count: seasons.length });
}

function RequestTitle({ request }: { request: Request }) {
  const { item_id, media_type, seasons, is_4k, poster, year } = request;
  const title = request.title || t('pages.pipeline.unknown_title');
  const sub = [media_type === 'tv' && seasonsText(seasons ?? []), is_4k && '4K'].filter(Boolean).join(' · ');
  const inside = (
    <>
      <UpcomingPoster entry={{ title, poster }} width={96} size="sm" />
      <span className="req-title-text">
        <span className="req-title-name">
          {title}
          {year && <span className="muted">{` (${year})`}</span>}
        </span>
        <span className="req-title-sub">{sub || (media_type === 'movie' ? t('item_type.Movie') : t('item_type.Series'))}</span>
      </span>
    </>
  );
  if (!item_id) return <span className="req-title">{inside}</span>;
  return <a className="req-title" href={`/items/${item_id}`}>{inside}</a>;
}

function AskedBy({ request: { user_id, user_name, has_image } }: { request: Request }) {
  const name = user_name || t('common.unknown');
  if (!user_id) return <span className="user-cell muted" title={t('pages.pipeline.unlinked_user')}>{name}</span>;
  return (
    <a className="user-cell" href={`/users/${user_id}`}>
      <Avatar id={user_id} name={user_name} size={22} hasImage={has_image} />
      {name}
    </a>
  );
}

// A colour always comes with an icon and a word.
const APPROVED = { tone: 'info', icon: 'check', label: t('pages.pipeline.state.approved') } as const;
const STATES: Record<string, Pick<StatusProps, 'tone' | 'icon'> & { label: string }> = {
  pending: { tone: 'warning', icon: 'clock', label: t('pages.pipeline.state.pending') },
  approved: APPROVED,
  processing: { tone: 'info', icon: 'download', label: t('pages.pipeline.state.processing') },
  partial: { tone: 'info', icon: 'download', label: t('pages.pipeline.state.partial') },
  available: { tone: 'good', icon: 'check', label: t('pages.pipeline.state.available') },
  declined: { tone: 'critical', icon: 'x', label: t('pages.pipeline.state.declined') },
  failed: { tone: 'critical', icon: 'alert', label: t('pages.pipeline.state.failed') },
  removed: { tone: 'info', icon: 'minus', label: t('pages.pipeline.state.removed') },
};

function RequestState({ state }: { state: string }) {
  const { tone, icon, label } = STATES[state] ?? APPROVED;
  return <Status tone={tone} icon={icon}>{label}</Status>;
}

function Watched({ request }: { request: Request }) {
  if (request.watched) {
    return <Status tone="good">{can('see_everyone') ? t('pages.pipeline.watched.by_them') : t('pages.pipeline.watched.yes')}</Status>;
  }
  if (request.watched_by_anyone) return <Status icon="users">{t('pages.pipeline.watched.by_someone_else')}</Status>;
  if (request.state === 'available') return <span className="muted">{t('pages.pipeline.watched.not_yet')}</span>;
  return <Nothing />;
}

// ---------------------------------------------------------------- what came of them

function NeverPlayed({ requests }: { requests: Request[] }) {
  if (!requests.length) return null;
  return (
    <Card flush title={t('pages.pipeline.never.title')} sub={t('pages.pipeline.never.sub')}>
      <DataTable
        rows={requests}
        rowKey={(request) => request.id}
        columns={[
          { key: 'title', header: t('pages.pipeline.col.title'), cell: (request) => <RequestTitle request={request} /> },
          can('see_everyone') && {
            key: 'user',
            header: t('pages.pipeline.col.asked_by'),
            cell: (request) => request.user_name || t('common.unknown'),
          },
          {
            key: 'since',
            header: t('pages.pipeline.never.here_since'),
            className: 'mono nowrap',
            value: (request) => request.available_at,
            cellProps: (request) => ({ title: dateTime(request.available_at) }),
            cell: (request) => relTime(request.available_at),
          },
        ]}
      />
    </Card>
  );
}

/** Who asks for what they then watch. One person is no comparison. */
function People({ people }: { people: Person[] }) {
  if (people.length < 2) return null;
  const numbers = { align: 'right', className: 'mono' } as const;
  return (
    <Card flush title={t('pages.pipeline.people.title')} sub={t('pages.pipeline.people.sub')}>
      <DataTable
        rows={people}
        rowKey={(person) => person.user_id ?? person.user_name}
        columns={[
          { key: 'person', header: t('pages.pipeline.people.person'), cell: (person) => <PersonName person={person} /> },
          { key: 'asked', header: t('pages.pipeline.people.asked_for'), ...numbers, cell: (person) => num(person.requests) },
          { key: 'arrived', header: t('pages.pipeline.people.arrived'), ...numbers, cell: (person) => num(person.arrived) },
          {
            key: 'watched',
            header: t('pages.pipeline.col.watched'),
            ...numbers,
            cell: ({ arrived, watched }) => (arrived ? `${num(watched)} · ${pct(watched / arrived)}` : '–'),
          },
        ]}
      />
    </Card>
  );
}

function PersonName({ person: { user_id, user_name } }: { person: Person }) {
  if (!user_id) return <span className="muted">{user_name}</span>;
  return (
    <a className="user-cell" href={`/users/${user_id}`}>
      <Avatar id={user_id} name={user_name} size={22} />
      {user_name}
    </a>
  );
}
