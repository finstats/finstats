// Server → Log: what Jellyfin itself wrote down.

import { useLayoutEffect } from 'react';
import { Nothing } from '@/components/nothing';
import { Paged } from '@/components/paged';
import { SearchField } from '@/components/search-field';
import { Status, type StatusProps } from '@/components/ui/badge';
import { Card } from '@/components/ui/card';
import { ChipButton, RemovableChip } from '@/components/ui/chip';
import { DataTable } from '@/components/ui/data-table';
import { EmptyState } from '@/components/ui/empty';
import { SkeletonTable } from '@/components/ui/skeleton';
import { api } from '@/lib/api';
import { DataView, useData } from '@/lib/data';
import { type ListFilters, listFiltersOf, NO_COUNT_YET, useFilters } from '@/lib/filters';
import { dateTime, relTime } from '@/lib/format';
import { t } from '@/lib/i18n';
import { navigate, type PageProps, type Prefetch } from '@/lib/router';
import type { Stamp } from '@/lib/types';

const PER_PAGE = 50;

const INFO = { tone: 'info', label: t('pages.events.level.info') } as const;
const LEVELS: Record<string, { tone: StatusProps['tone']; label: string }> = {
  critical: { tone: 'critical', label: t('pages.events.level.critical') },
  fatal: { tone: 'critical', label: t('pages.events.level.fatal') },
  error: { tone: 'critical', label: t('pages.events.level.error') },
  warning: { tone: 'warning', label: t('pages.events.level.warning') },
  warn: { tone: 'warning', label: t('pages.events.level.warning') },
  information: INFO,
  info: INFO,
  debug: { tone: 'info', label: t('pages.events.level.debug') },
  trace: { tone: 'info', label: t('pages.events.level.trace') },
};

interface LogEntry {
  id: number;
  date: Stamp;
  severity?: string | null;
  name: string;
  overview?: string | null;
  type?: string | null;
  user_id?: string | null;
  user_name?: string | null;
}
interface LogPage { rows: LogEntry[]; page?: number; per_page?: number; total: number }

interface Filters extends ListFilters { q: string; type: string }
const filtersOf = (query: URLSearchParams): Filters => ({
  q: query.get('q') || '',
  type: query.get('type') || '',
  ...listFiltersOf(query),
});

/** The answer carries the filters it is of: while another is on its way, what is on screen is still of the ones before. */
async function loadEvents(filters: Filters, signal?: AbortSignal) {
  const page: LogPage = await api.get('/events', { ...filters, per_page: PER_PAGE }, { signal });
  return { ...page, filtered: !!(filters.q || filters.type) };
}

export const prefetchEvents: Prefetch = ({ query, signal }) => [() => loadEvents(filtersOf(query), signal)];

/** `/events` was the log's own page; it lives under Server now, and the old address forwards with its filters. */
export function EventsPage(_: PageProps) {
  useLayoutEffect(() => navigate('/server/log' + location.search, { replace: true, scroll: false }), []);
  return null;
}

export function LogSection({ query }: { query: URLSearchParams }) {
  const { filters, change, toPage } = useFilters(filtersOf(query));
  const view = useData((signal) => loadEvents(filters, signal), [filters]);

  return (
    <div className="fui-sections__body stack">
      <div className="filters">
        <SearchField
          value={filters.q}
          onSearch={(q) => change({ q })}
          label={t('pages.events.search_aria')}
          placeholder={t('pages.events.search_placeholder')}
        />
        <span>
          {filters.type && (
            <RemovableChip removeLabel={t('pages.events.remove_type')} onRemove={() => change({ type: '' })}>
              {t('pages.events.type_chip', { type: filters.type })}
            </RemovableChip>
          )}
        </span>
      </div>
      <p className="result-count" aria-live="polite">
        {view.data ? t('pages.events.entries', { count: view.data.total }) : NO_COUNT_YET}
      </p>
      <Card flush id="log">
        <DataView view={view} skeleton={<SkeletonTable />}>
          {(log) => (
            <Paged
              shown={log.rows.length}
              page={log.page || filters.page}
              perPage={log.per_page || PER_PAGE}
              total={log.total}
              onPage={toPage}
              empty={log.filtered
                ? <EmptyState title={t('pages.events.empty_filtered')} />
                : <EmptyState title={t('pages.events.empty')}>{t('pages.events.empty_sub')}</EmptyState>}
            >
              <LogTable entries={log.rows} filters={filters} onFilter={change} />
            </Paged>
          )}
        </DataView>
      </Card>
    </div>
  );
}

interface LogTableProps {
  entries: LogEntry[];
  filters: Filters;
  onFilter: (changed: Partial<Filters>) => void;
}

function LogTable({ entries, filters, onFilter }: LogTableProps) {
  return (
    <DataTable
      className="events"
      rows={entries}
      rowKey={(entry) => entry.id}
      server={{ key: filters.sort, dir: filters.dir, onSort: (sort, dir) => onFilter({ sort, dir }) }}
      columns={[
        {
          key: 'when',
          header: t('pages.events.col.when'),
          sort: 'desc',
          className: 'mono nowrap',
          cellProps: (entry) => ({ title: dateTime(entry.date) }),
          cell: (entry) => relTime(entry.date),
        },
        { key: 'level', header: t('pages.events.col.level'), sort: false, cell: (entry) => <Level severity={entry.severity} /> },
        {
          key: 'event',
          header: t('pages.events.col.event'),
          cell: (entry) => (
            <>
              <div className="event-name">{entry.name}</div>
              {entry.overview && <div className="event-overview">{entry.overview}</div>}
            </>
          ),
        },
        {
          key: 'user',
          header: t('pages.events.col.user'),
          cell: (entry) => entry.user_id
            ? <a href={`/users/${entry.user_id}`}>{entry.user_name || t('pages.events.col.user')}</a>
            : <Nothing />,
        },
        {
          key: 'type',
          header: t('pages.events.col.type'),
          cell: ({ type }) => type && (
            <ChipButton mono title={t('pages.events.only_this_type')} onClick={() => onFilter({ type })}>{type}</ChipButton>
          ),
        },
      ]}
    />
  );
}

function Level({ severity }: { severity: string | null | undefined }) {
  const { tone, label } = LEVELS[String(severity || '').toLowerCase()] ?? INFO;
  return <Status tone={tone}>{label}</Status>;
}
