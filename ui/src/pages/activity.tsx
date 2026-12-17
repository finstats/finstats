// /activity: every play, newest first, narrowed by the filters and sorted and paged by the server. For those who may
// bring a play back it holds the trash as well.

import { type ReactNode, useState } from 'react';
import { Card } from '@/components/ui/card';
import { RemovableChip } from '@/components/ui/chip';
import { MultiSelect } from '@/components/ui/combobox';
import { PlainTable } from '@/components/ui/data-table';
import { EmptyState } from '@/components/ui/empty';
import { Icon } from '@/components/ui/icon';
import { PageHeader } from '@/components/ui/page-header';
import { SkeletonTable } from '@/components/ui/skeleton';
import { toast } from '@/components/ui/toast';
import { FilterBar } from '@/components/filters';
import { Paged } from '@/components/paged';
import { openPlayModal } from '@/components/play-modal';
import { PlaysTable } from '@/components/plays-table';
import { SearchField } from '@/components/search-field';
import { WriteButton } from '@/components/write-button';
import { api } from '@/lib/api';
import { DataView, useData } from '@/lib/data';
import { dateTime, TRACKERS } from '@/lib/format';
import { useTitle } from '@/lib/hooks';
import { t } from '@/lib/i18n';
import { during, inASentence, keepPeriod, type Period, periodOf } from '@/lib/period';
import { usePresetsAhead } from '@/lib/presets-ahead';
import { type PageProps, type Prefetch, replaceQuery } from '@/lib/router';
import { can } from '@/lib/state';
import type { Play, Stamp } from '@/lib/types';
import { useKept } from '@/lib/use-kept';

const PER_PAGE = 50;

// Ticked, not chosen: films and episodes without music is a question worth being able to ask. "All" is nothing ticked,
// so it is not one of these.
const METHODS = [
  { value: 'DirectPlay', label: t('play_method.DirectPlay') },
  { value: 'DirectStream', label: t('play_method.DirectStream') },
  { value: 'Transcode', label: t('play_method.Transcode') },
];
const TYPES = [
  { value: 'Movie', label: t('pages.activity.type.movies') },
  { value: 'Episode', label: t('pages.activity.type.episodes') },
  { value: 'Audio', label: t('pages.activity.type.music') },
  { value: 'Other', label: t('common.other') },
];

/** The filters as the address has them. Several ticked are separated by commas. */
function filtersOf(query: URLSearchParams) {
  const get = (name: string) => query.get(name) || '';
  return {
    period: periodOf(query),
    user_id: can('see_everyone') ? get('user_id') : '',
    method: get('method'),
    type: get('type'),
    q: get('q'),
    item_id: get('item_id'),
    series_id: get('series_id'),
    source: get('source'),
    sort: get('sort'),
    dir: get('dir') as 'asc' | 'desc' | '',
    page: Math.max(1, Number(get('page')) || 1),
    /** The trash instead of the history: only for those who may bring a play back. */
    deleted: get('deleted') === '1' && can('manage') ? 1 : '',
  };
}
type Filters = ReturnType<typeof filtersOf>;
type ChangeFilters = (changes: Partial<Filters>) => void;

interface Answer {
  total: number;
  page?: number;
  per_page?: number;
  rows: (Play & { deleted_at?: Stamp; purge_at?: Stamp })[];
  /** The trackers this history holds plays of. */
  sources?: string[];
  in_trash?: number | null;
}

/** The plays, and the filters they are the answer to: while others are asked for, it is still those that are shown. */
async function loadActivity(filters: Filters, signal: AbortSignal) {
  const { period, ...others } = filters;
  const answer: Answer = await api.get('/activity', { ...during(period), ...others, per_page: PER_PAGE }, { signal });
  return { filters, answer };
}
type Shown = Awaited<ReturnType<typeof loadActivity>>;

export const prefetchActivity: Prefetch = ({ query, signal }) => [() => loadActivity(filtersOf(query), signal)];

export function ActivityPage({ query }: PageProps) {
  useTitle(t('nav.activity'));
  const [filters, setFilters] = useState(() => filtersOf(query));
  const view = useData((signal) => loadActivity(filters, signal), [filters]);
  const { period, page, ...others } = filters;
  usePresetsAhead(
    { settled: !!view.data, shown: period, of: JSON.stringify(others) },
    (days, signal) => loadActivity({ ...filters, period: days, page: 1 }, signal),
  );
  const shown = useKept(view.data);
  // The choice of tracker is of the history's; the trash leaves it as it was.
  const sources = useKept(shown?.filters.deleted ? undefined : shown?.answer.sources);

  // Another question starts at its first page.
  const change: ChangeFilters = (changes) => {
    const next = { ...filters, page: 1, ...changes };
    const { period: asked, ...rest } = next;
    replaceQuery({ ...during(asked), ...rest, page: next.page > 1 ? next.page : '' });
    setFilters(next);
  };

  return (
    <>
      <PageHeader title={t('nav.activity')} sub={t('pages.activity.sub')} />
      <ActivityFilters filters={filters} sources={sources ?? []} onChange={change} />
      <p className="result-count" aria-live="polite">
        {shown && <Summary {...shown} onChange={change} />}
      </p>
      <Card flush>
        <DataView view={view} skeleton={<SkeletonTable />}>
          {(data) => <Plays {...data} onChange={change} onReload={view.reload} />}
        </DataView>
      </Card>
    </>
  );
}

// ---------------------------------------------------------------- the filters

interface ActivityFiltersProps { filters: Filters; sources: string[]; onChange: ChangeFilters }

function ActivityFilters({ filters, sources, onChange }: ActivityFiltersProps) {
  const onPeriod = (period: Period) => {
    keepPeriod(period);
    onChange({ period });
  };
  return (
    <FilterBar period={filters.period} onPeriod={onPeriod} userId={filters.user_id} onUser={(user_id) => onChange({ user_id })}>
      <MultiSelect
        label={t('pages.activity.play_method')}
        allLabel={t('pages.activity.all_methods')}
        options={METHODS}
        value={filters.method}
        onChange={(method) => onChange({ method })}
      />
      <MultiSelect
        label={t('pages.activity.media_type')}
        allLabel={t('pages.activity.all_types')}
        options={TYPES}
        value={filters.type}
        onChange={(type) => onChange({ type })}
      />
      <div className="seg-slot">
        <SourceSelect held={sources} value={filters.source} onChange={(source) => onChange({ source })} />
      </div>
      <SearchField
        value={filters.q}
        placeholder={t('pages.activity.search_placeholder')}
        label={t('pages.activity.search_label')}
        onSearch={(q) => onChange({ q })}
      />
      {(filters.item_id || filters.series_id) && (
        <RemovableChip
          removeLabel={t('pages.activity.remove_title_filter')}
          onRemove={() => onChange({ item_id: '', series_id: '' })}
        >
          {filters.series_id ? t('pages.activity.one_series') : t('pages.activity.one_title')}
        </RemovableChip>
      )}
    </FilterBar>
  );
}

interface SourceSelectProps { held: string[]; value: string; onChange: (source: string) => void }

/** Which tracker recorded a play. With one, or none, there is nothing to choose between. */
function SourceSelect({ held, value, onChange }: SourceSelectProps) {
  // One that is filtered on is offered even where there is none of it: somebody who arrived with it in the address can see
  // why the page is empty, and clear it.
  const asked = value.split(',').map((source) => source.trim());
  const offered = [...new Set([...held, ...asked])].filter((source) => TRACKERS[source]);
  if (offered.length < 2) return null;
  return (
    <MultiSelect
      label={t('pages.activity.recorded_by')}
      allLabel={t('pages.activity.all_trackers')}
      options={offered.map((source) => ({ value: source, label: TRACKERS[source]! }))}
      value={value}
      onChange={onChange}
    />
  );
}

/** How many there are, and the way into the trash and out of it. */
function Summary({ filters, answer, onChange }: Shown & { onChange: ChangeFilters }) {
  if (filters.deleted) {
    return (
      <>
        {t('pages.activity.trash.summary', { count: answer.total })}
        {' · '}
        <SwitchLink onPress={() => onChange({ deleted: '' })}>{t('pages.activity.trash.back')}</SwitchLink>
      </>
    );
  }
  return (
    <>
      {`${t('terms.play', { count: answer.total })} · ${inASentence(filters.period)}`}
      {!!answer.in_trash && (
        <>
          {' · '}
          <SwitchLink className="trash-link" onPress={() => onChange({ deleted: 1 })}>
            <Icon name="trash" size={12} />
            {` ${t('pages.activity.recently_deleted', { count: answer.in_trash })}`}
          </SwitchLink>
        </>
      )}
    </>
  );
}

function SwitchLink({ onPress, ...props }: { onPress: () => void; className?: string; children: ReactNode }) {
  return <a {...props} href="#" onClick={(event) => { event.preventDefault(); onPress(); }} />;
}

// ---------------------------------------------------------------- the list

interface PlaysProps extends Shown {
  onChange: ChangeFilters;
  onReload: () => Promise<void>;
}

function Plays({ filters, answer, onChange, onReload }: PlaysProps) {
  const { rows, total, page = filters.page, per_page: perPage = PER_PAGE } = answer;
  const toPage = (to: number) => {
    onChange({ page: to });
    window.scrollTo({ top: 0 });
  };
  return (
    <Paged
      shown={rows.length}
      page={page}
      perPage={perPage}
      total={total}
      onPage={toPage}
      empty={filters.deleted ? <EmptyTrash /> : <EmptyState title={t('pages.activity.empty')} />}
    >
      {filters.deleted ? <TrashTable plays={rows} onRestored={onReload} /> : (
        <PlaysTable
          plays={rows}
          showUser={can('see_everyone')}
          sort={{ key: filters.sort, dir: filters.dir, onSort: (sort, dir) => onChange({ sort, dir }) }}
          onOpen={(play) => openPlayModal(play, { onDeleted: onReload })}
        />
      )}
    </Paged>
  );
}

const EmptyTrash = () => (
  <EmptyState title={t('pages.activity.trash.empty_title')}>
    {t('pages.activity.trash.empty_body')}
  </EmptyState>
);

/** Recently deleted: each play with when it goes for good, and the button that brings it back. Not sorted here: the list
 *  is paged, and the newest deletion first is the order that matters. */
function TrashTable({ plays, onRestored }: { plays: Answer['rows']; onRestored: () => Promise<void> }) {
  return (
    <PlainTable
      className="trash"
      rows={plays}
      rowKey={(play) => play.id}
      rowProps={(play) => ({ 'data-id': play.id })}
      columns={[
        {
          key: 'title',
          header: t('plays_table.title'),
          sort: false,
          cell: (play) => (play.series_name ? `${play.series_name} · ${play.item_name}` : play.item_name),
        },
        can('see_everyone') && {
          key: 'person',
          header: t('pages.activity.trash.person'),
          sort: false,
          cell: (play) => play.user_name,
        },
        {
          key: 'played',
          header: t('pages.activity.trash.played'),
          sort: false,
          cell: (play) => dateTime(play.started_at),
        },
        {
          key: 'deleted',
          header: t('pages.activity.trash.deleted'),
          sort: false,
          cell: (play) => dateTime(play.deleted_at),
        },
        {
          key: 'purge',
          header: t('pages.activity.trash.purge_at'),
          sort: false,
          cell: (play) => dateTime(play.purge_at),
        },
        {
          key: 'restore',
          header: '',
          sort: false,
          align: 'right',
          cell: (play) => <RestoreButton play={play} onRestored={onRestored} />,
        },
      ]}
    />
  );
}

function RestoreButton({ play, onRestored }: { play: Play; onRestored: () => Promise<void> }) {
  async function restore() {
    await api.put(`/activity/${play.id}`, { deleted: false });
    toast({ text: t('pages.activity.trash.restored', { title: play.item_name }), tone: 'good' });
  }
  return (
    <WriteButton
      write={restore}
      onDone={onRestored}
      busyLabel={t('pages.activity.trash.restoring')}
      refusal={(reason) => t('pages.activity.trash.restore_failed', { reason })}
    >
      <Icon name="refresh" size={13} />
      {t('pages.activity.trash.restore')}
    </WriteButton>
  );
}
