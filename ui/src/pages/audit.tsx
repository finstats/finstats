// Server → Audit: what changed in FinStats, and who did it. Jellyfin administrators only: the server refuses everyone
// else. It reads like the server's log: a search, a kind to pin, and paging.

import { Avatar } from '@/components/media';
import { Nothing } from '@/components/nothing';
import { Paged } from '@/components/paged';
import { SearchField } from '@/components/search-field';
import { Card } from '@/components/ui/card';
import { ChipButton, RemovableChip } from '@/components/ui/chip';
import { DataTable } from '@/components/ui/data-table';
import { EmptyState } from '@/components/ui/empty';
import { Icon } from '@/components/ui/icon';
import { SkeletonTable } from '@/components/ui/skeleton';
import { api } from '@/lib/api';
import { DataView, useData } from '@/lib/data';
import { type ListFilters, listFiltersOf, NO_COUNT_YET, useFilters } from '@/lib/filters';
import { dateTime, relTime } from '@/lib/format';
import { t } from '@/lib/i18n';
import type { Prefetch } from '@/lib/router';
import { type AuditEntry, detailOf } from '@/pages/audit/detail';

const PER_PAGE = 50;
const KINDS = [
  'sign_in', 'sign_in_failed', 'sign_in_refused', 'sign_out', 'setup_completed',
  'key_created', 'key_changed', 'key_rolled', 'key_revoked', 'key_used', 'key_refused',
  'setting_changed', 'permissions_changed',
  'service_added', 'service_changed', 'service_removed',
  'target_added', 'target_changed', 'target_removed',
  'backup_made', 'backup_restored', 'backup_deleted', 'backup_undeleted', 'backup_downloaded',
  'task_run', 'task_schedule_changed', 'import_started', 'import_finished',
  'play_deleted', 'plays_deleted', 'play_undeleted', 'trash_purged', 'title_located',
  'alert_resolved', 'alert_reopened',
  'finding_dismissed', 'finding_undismissed',
  'profile_published', 'profile_changed', 'profile_unpublished',
  'profile_link_reset', 'appearance_changed', 'welcomed',
];
const KIND_LABEL: Record<string, string> = Object.fromEntries(KINDS.map((kind) => [kind, t(`pages.audit.kind.${kind}`)]));
/** One this page does not know yet is shown as the server names it. */
const kindLabel = (kind: string) => KIND_LABEL[kind] || kind;

interface AuditPage { rows: AuditEntry[]; page?: number; per_page?: number; total: number }

interface Filters extends ListFilters { q: string; kind: string }
const filtersOf = (query: URLSearchParams): Filters => ({
  q: query.get('q') || '',
  kind: query.get('kind') || '',
  ...listFiltersOf(query),
});

/** The answer carries the filters it is of: while another is on its way, what is on screen is still of the ones before. */
async function loadAudit(filters: Filters, signal?: AbortSignal) {
  const page: AuditPage = await api.get('/audit', { ...filters, per_page: PER_PAGE }, { signal });
  return { ...page, filtered: !!(filters.q || filters.kind) };
}

export const prefetchAudit: Prefetch = ({ query, signal }) => [() => loadAudit(filtersOf(query), signal)];

export function AuditSection({ query }: { query: URLSearchParams }) {
  const { filters, change, toPage } = useFilters(filtersOf(query));
  const view = useData((signal) => loadAudit(filters, signal), [filters]);

  return (
    <div className="fui-sections__body stack">
      <div className="filters">
        <SearchField
          value={filters.q}
          onSearch={(q) => change({ q })}
          label={t('pages.audit.search_aria')}
          placeholder={t('pages.audit.search_placeholder')}
        />
        <span>
          {filters.kind && (
            <RemovableChip removeLabel={t('pages.audit.remove_kind')} onRemove={() => change({ kind: '' })}>
              {t('pages.audit.kind_chip', { kind: kindLabel(filters.kind) })}
            </RemovableChip>
          )}
        </span>
      </div>
      <p className="result-count" aria-live="polite">
        {view.data ? t('pages.audit.entries', { count: view.data.total }) : NO_COUNT_YET}
      </p>
      <Card flush id="audit">
        <DataView view={view} skeleton={<SkeletonTable />}>
          {(audit) => (
            <Paged
              shown={audit.rows.length}
              page={audit.page || filters.page}
              perPage={audit.per_page || PER_PAGE}
              total={audit.total}
              onPage={toPage}
              empty={audit.filtered
                ? <EmptyState title={t('pages.audit.empty_filtered')} />
                : <EmptyState title={t('pages.audit.empty')}>{t('pages.audit.empty_sub')}</EmptyState>}
            >
              <AuditTable entries={audit.rows} filters={filters} onFilter={change} />
            </Paged>
          )}
        </DataView>
      </Card>
    </div>
  );
}

interface AuditTableProps {
  entries: AuditEntry[];
  filters: Filters;
  onFilter: (changed: Partial<Filters>) => void;
}

function AuditTable({ entries, filters, onFilter }: AuditTableProps) {
  return (
    <DataTable
      className="audit"
      rows={entries}
      rowKey={(entry) => entry.id}
      server={{ key: filters.sort, dir: filters.dir, onSort: (sort, dir) => onFilter({ sort, dir }) }}
      columns={[
        {
          key: 'when',
          header: t('pages.audit.col.when'),
          sort: 'desc',
          className: 'mono nowrap',
          cellProps: (entry) => ({ title: dateTime(entry.at) }),
          cell: (entry) => relTime(entry.at),
        },
        { key: 'user', header: t('pages.audit.col.who'), cell: (entry) => <Who entry={entry} /> },
        {
          key: 'kind',
          header: t('pages.audit.col.what'),
          cell: (entry) => (
            <div className="event-name">
              <ChipButton title={t('pages.audit.only_this_kind')} onClick={() => onFilter({ kind: entry.kind })}>
                {kindLabel(entry.kind)}
              </ChipButton>
              <Outcome outcome={entry.outcome} />
              {entry.key_name && <span className="muted">{` ${t('pages.audit.via_key', { name: entry.key_name })}`}</span>}
            </div>
          ),
        },
        {
          key: 'detail',
          header: t('pages.audit.col.detail'),
          sort: false,
          className: 'wrap-cell',
          cell: (entry) => <div className="event-overview">{detailOf(entry)}</div>,
        },
        {
          key: 'from',
          header: t('pages.audit.col.from'),
          sort: false,
          className: 'mono',
          cell: (entry) => entry.ip || <Nothing />,
        },
      ]}
    />
  );
}

/** Somebody signed in, a name somebody typed, or FinStats itself. */
function Who({ entry }: { entry: AuditEntry }) {
  if (entry.user_id) {
    return (
      <span className="user-cell">
        <Avatar id={entry.user_id} name={entry.user_name || '?'} size={20} hasImage={entry.has_image} />
        <a href={`/users/${entry.user_id}`}>{entry.user_name || t('pages.audit.user')}</a>
      </span>
    );
  }
  if (entry.user_name) return <span className="muted" title={t('pages.audit.as_typed')}>{entry.user_name}</span>;
  return <span className="muted">FinStats</span>;
}

const OUTCOMES: Record<string, { className: string; label: string }> = {
  failed: { className: 'sev-critical', label: t('pages.audit.outcome.failed') },
  refused: { className: 'sev-warning', label: t('pages.audit.outcome.refused') },
};

/** Said only when it did not go well. */
function Outcome({ outcome }: { outcome: string | null | undefined }) {
  const how = OUTCOMES[outcome ?? ''];
  if (!how) return null;
  return <span className={`fui-badge--status ${how.className}`}><Icon name="alert" size={12} />{how.label}</span>;
}
