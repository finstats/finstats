// Simple mode's history table: every play, a row each, the way a classic stats server lists them. Shared by History and by
// the History tab of a library, a person and a title, each narrowing the same list. Sorted, searched and paged on the
// server: it is a paginated list, so the browser never sorts it.

import { type ReactNode, useEffect, useState } from 'react';
import { type Column, DataTable, type ServerSort } from '@/components/ui/data-table';
import { Icon } from '@/components/ui/icon';
import { Pagination } from '@/components/ui/pagination';
import { Segmented } from '@/components/ui/segmented';
import { SkeletonLine } from '@/components/ui/skeleton';
import { UserPicker } from '@/components/filters';
import { api } from '@/lib/api';
import { DataView, useData, useLeaveEmptyPage } from '@/lib/data';
import { debounce, episodeCode } from '@/lib/format';
import { useLatest } from '@/lib/hooks';
import { t, tNode } from '@/lib/i18n';
import { replaceQuery } from '@/lib/router';
import { can } from '@/lib/state';
import { store } from '@/lib/store';
import type { Play, PlayDetails } from '@/lib/types';
import { mediaIcon, minutesText } from './platform';
import { WaitingTable } from './waiting-table';

const SIZES = [25, 50, 100];
const SIZE_KEY = 'finstats.simplePageSize';
const KINDS = [
  { value: '', label: t('simple.history.kind.all') },
  { value: 'Movie', label: t('simple.history.kind.movies') },
  { value: 'Episode', label: t('simple.history.kind.shows') },
  { value: 'Audio', label: t('simple.history.kind.music') },
];

// ---------------------------------------------------------------- what a reader may change

/** Kept in the address, as the FinStats layout's Activity keeps its own, so Back from a title finds them again. */
interface Filters {
  type: string;
  q: string;
  user_id: string;
  sort: string;
  dir: ServerSort['dir'];
  page: number;
}

/** What narrows a list for good: a library, a person, a title. */
type Fixed = { library_id?: string; user_id?: string; item_id?: string; series_id?: string };

function askedFor(address: URLSearchParams, anyone: boolean): Filters {
  const type = address.get('type') ?? '';
  return {
    type: KINDS.some((kind) => kind.value === type) ? type : '',
    q: address.get('q') ?? '',
    user_id: (anyone && address.get('user_id')) || '',
    sort: address.get('sort') ?? '',
    dir: (address.get('dir') ?? '') as ServerSort['dir'],
    page: Math.max(1, Number(address.get('page')) || 1),
  };
}

/** Writes the filters into the address; the page's own part of it (its tab) stays. */
function keepInAddress({ page, ...filters }: Filters): void {
  const others = Object.fromEntries(new URLSearchParams(location.search));
  replaceQuery({ ...others, ...filters, page: page > 1 ? page : '' });
}

function keptSize(): number {
  const size = Number(store.get(SIZE_KEY));
  return SIZES.includes(size) ? size : SIZES[0]!;
}

// ---------------------------------------------------------------- the list

interface Answer { total: number; page: number; per_page: number; rows: HistoryPlay[] }
type HistoryPlay = Play & Pick<PlayDetails, 'paused_s'>;

export interface HistoryListProps {
  /** Names its search field. */
  id: string;
  /** What heads it, before its controls. */
  heading: ReactNode;
  fixed?: Fixed;
}

/** Plays with their filters: the media kind, a search, the person (with see_everyone, where none is fixed), the order
 *  and the page. */
export function HistoryList({ id, heading, fixed = {} }: HistoryListProps) {
  const anyone = can('see_everyone') && !fixed.user_id;
  const [filters, setFilters] = useState(() => askedFor(new URLSearchParams(location.search), anyone));
  const [perPage, setPerPage] = useState(keptSize);
  const { type, q, sort, dir, page } = filters;

  // Anything but a step to another page starts from the first.
  function change(some: Partial<Filters>) {
    const next = { ...filters, page: 1, ...some };
    setFilters(next);
    keepInAddress(next);
  }
  function resize(size: number) {
    store.set(SIZE_KEY, String(size));
    setPerPage(size);
    change({});
  }

  const view = useData<Answer>((signal) => {
    const user_id = fixed.user_id ?? filters.user_id;
    return api.get('/activity', { days: 0, ...fixed, type, q, user_id, sort, dir, page, per_page: perPage }, { signal });
  }, [filters, perPage]);

  const order: ServerSort = { key: sort, dir, onSort: (by, way) => change({ sort: by, dir: way }) };
  return (
    <>
      <div className="simple-panel-head">
        {heading}
        <div className="simple-head__tools">
          {anyone && (
            <div className="simple-history__who">
              <UserPicker value={filters.user_id} onChange={(user_id) => change({ user_id })} />
            </div>
          )}
          <Segmented label={t('simple.history.media')} value={type} options={KINDS} onChange={(kind) => change({ type: kind })} />
        </div>
      </div>
      <div className="simple-panel">
        <div className="simple-table__bar">
          <label className="simple-table__show">
            {tNode('simple.history.show_entries', { size: <PageSize value={perPage} onChange={resize} /> })}
          </label>
          <label className="simple-table__find">
            {t('simple.history.search_label')}
            <SearchField id={`${id}-q`} value={q} onChange={(words) => change({ q: words })} />
          </label>
        </div>
        <DataView view={view} skeleton={<HistoryWaiting rows={perPage} sort={order} />}>
          {(answer) => <HistoryRows {...answer} asked={page} sort={order} onPage={(to) => change({ page: to })} />}
        </DataView>
      </div>
    </>
  );
}

function PageSize({ value, onChange }: { value: number; onChange: (size: number) => void }) {
  return (
    <select
      className="fui-field__input simple-table__size"
      aria-label={t('simple.history.per_page')}
      value={value}
      onChange={(event) => onChange(Number(event.currentTarget.value))}
    >
      {SIZES.map((size) => <option key={size} value={size}>{size}</option>)}
    </select>
  );
}

interface SearchFieldProps {
  id: string;
  value: string;
  onChange: (words: string) => void;
}

/** Searches once the typing rests. */
function SearchField({ id, value, onChange }: SearchFieldProps) {
  const latest = useLatest(onChange);
  const [search] = useState(() => debounce((words: string) => latest.current(words.trim()), 250));
  useEffect(() => search.cancel, []);   // or it would write this list's address over the next page's

  return (
    <input
      className="fui-field__input simple-table__search"
      id={id}
      type="search"
      defaultValue={value}
      placeholder={t('search.label')}
      aria-label={t('simple.history.search_aria')}
      autoComplete="off"
      onChange={(event) => search(event.currentTarget.value)}
    />
  );
}

interface HistoryRowsProps extends Answer {
  /** The page asked for, which a shorter list may not have. */
  asked: number;
  sort: ServerSort;
  onPage: (page: number) => void;
}

function HistoryRows({ rows, total, page, per_page: perPage, asked, sort, onPage }: HistoryRowsProps) {
  const leaving = useLeaveEmptyPage({ shown: rows.length, page: asked, perPage, total }, onPage);
  if (leaving) return null;

  const from = total ? (page - 1) * perPage + 1 : 0, to = Math.min(total, page * perPage);
  return (
    <>
      {rows.length ? <HistoryTable rows={rows} sort={sort} /> : <p className="simple-empty">{t('simple.history.empty')}</p>}
      <div className="simple-table__foot">
        <span className="simple-table__count">{t('simple.history.showing', { from, to, total })}</span>
        {total > perPage && <Pagination page={page} perPage={perPage} total={total} onPage={onPage} />}
      </div>
    </>
  );
}

/** A page of the list before it is known: its table with its headings, and the line under it. */
function HistoryWaiting({ rows, sort }: { rows: number; sort: ServerSort }) {
  return (
    <>
      <WaitingTable rows={rows} columns={columns()} server={sort} dense />
      <div className="simple-table__foot">
        <span className="simple-table__count"><SkeletonLine width={200} height={9} /></span>
      </div>
    </>
  );
}

// ---------------------------------------------------------------- the table

/** What this person may not see has no column. */
const columns = () => [DATE, can('see_everyone') && USER, can('see_network') && ADDRESS, ...REST];

function HistoryTable({ rows, sort }: { rows: HistoryPlay[]; sort: ServerSort }) {
  return (
    <DataTable
      className="simple-table"
      dense
      hover
      rows={rows}
      rowKey={(play) => play.id}
      columns={columns()}
      server={sort}
    />
  );
}

const two = (n: number) => String(n).padStart(2, '0');
function dayText(at: number): string {
  const d = new Date(at * 1000);
  return `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}`;
}
function timeText(at: number): string {
  const d = new Date(at * 1000);
  return `${two(d.getHours())}:${two(d.getMinutes())}`;
}

const DATE: Column<HistoryPlay> = {
  key: 'when',
  header: t('simple.history.col.date'),
  sort: 'desc',
  className: 'mono',
  cell: (play) => dayText(play.started_at),
};
const USER: Column<HistoryPlay> = {
  key: 'user',
  header: t('plays_table.user'),
  sort: 'asc',
  cell: (play) => (play.user_id ? <a href={`/users/${play.user_id}`}>{play.user_name}</a> : play.user_name),
};
const ADDRESS: Column<HistoryPlay> = {
  key: 'ip',
  header: t('simple.history.col.ip'),
  sort: 'asc',
  className: 'mono',
  cell: (play) => play.remote_ip || t('simple.history.na'),
};
const REST: Column<HistoryPlay>[] = [
  { key: 'client', header: t('simple.history.col.platform'), sort: 'asc', cell: (play) => play.client },
  { key: 'player', header: t('simple.history.col.player'), sort: false, cell: (play) => play.device_name },
  { key: 'title', header: t('plays_table.title'), sort: 'asc', className: 'simple-table__title', cell: titleOf },
  { key: 'started', header: t('simple.history.col.started'), sort: false, className: 'mono', cell: (play) => timeText(play.started_at) },
  { key: 'paused', header: t('simple.history.col.paused'), sort: false, cell: (play) => minutesText(play.paused_s) },
  {
    key: 'stopped',
    header: t('simple.history.col.stopped'),
    sort: false,
    className: 'mono',
    cell: (play) => (play.active || !play.ended_at ? t('simple.history.na') : timeText(play.ended_at)),
  },
  { key: 'watched', header: t('simple.history.col.duration'), sort: 'desc', cell: (play) => minutesText(play.duration_s) },
  { key: 'progress', header: '', cell: (play) => <Watched share={play.completion} /> },
];

function titleOf(play: HistoryPlay): ReactNode {
  const code = episodeCode(play.season_number, play.episode_number);
  const episode = `${play.series_name} - ${play.item_name}${code && ` (${code})`}`;
  return (
    <TitleWithKind
      id={play.item_exists === false ? null : play.item_id}
      type={play.item_type}
      name={play.series_name ? episode : play.item_name || t('common.unknown_item')}
    />
  );
}

export interface TitleWithKindProps {
  /** Without one (a title that is gone) it is no link. */
  id: string | null | undefined;
  type: string | null | undefined;
  name: string;
}

/** A title in a table, the icon of its kind before it. */
export function TitleWithKind({ id, type, name }: TitleWithKindProps) {
  return (
    <span className="simple-title">
      <span className="simple-kind" data-type={type ?? ''} aria-hidden="true"><Icon name={mediaIcon(type)} size={14} /></span>
      {id ? <a href={`/items/${id}`}>{name}</a> : <span>{name}</span>}
    </span>
  );
}

/** How far a play got, drawn as a circle filled that far: empty, a quarter, half, three quarters, whole. */
function Watched({ share }: { share: number | null | undefined }) {
  const percent = Math.round((share ?? 0) * 100);
  const quarters = Math.round(Math.min(1, Math.max(0, share ?? 0)) * 4);
  return (
    <span
      className="simple-done"
      role="img"
      aria-label={share == null ? t('common.unknown') : t('simple.history.done_aria', { percent })}
      title={share == null ? t('common.unknown') : t('simple.history.done_title', { percent })}
      style={{ '--done': `${quarters * 25}%` } as React.CSSProperties}
    />
  );
}
