// Server → Library health: what is wrong with a file only shows beside its neighbours: a hole in a season, a season in
// another resolution, the same film twice, a file far too thin for what it claims, a dub that stops, a title Jellyfin
// never identified. The server works the findings out after a library read; this only draws them, and FinStats changes
// nothing in Jellyfin. A tile per kind picks the list below it; a finding can be set aside, and comes back by itself
// when the file behind it changes.

import { OpenInJellyfin, Poster } from '@/components/media';
import { Nothing } from '@/components/nothing';
import { Paged } from '@/components/paged';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { DataTable } from '@/components/ui/data-table';
import { EmptyState } from '@/components/ui/empty';
import { Icon } from '@/components/ui/icon';
import { Skeleton, SkeletonTable, SkeletonTiles } from '@/components/ui/skeleton';
import { StatTileButton, StatTiles } from '@/components/ui/stat-tile';
import { api } from '@/lib/api';
import { DataView, useData } from '@/lib/data';
import { type ListFilters, listFiltersOf, NO_COUNT_YET, useFilters } from '@/lib/filters';
import { bytes, dateTime, num, relTime } from '@/lib/format';
import { lang, t } from '@/lib/i18n';
import type { Prefetch } from '@/lib/router';
import { can } from '@/lib/state';
import type { Stamp } from '@/lib/types';
import { askDismiss, BringBackButton, SetAside } from '@/pages/health/dismiss';
import { Evidence } from '@/pages/health/evidence';
import { describe, type Finding, KINDS } from '@/pages/health/finding';

export { KINDS };

interface KindCount { kind: string; count: number; dismissed: number; wasted_bytes?: number | null }
interface LibraryCount { id: string; name?: string | null; count: number }
/** `/api/library/health`. */
interface Summary { computed_at?: Stamp | null; kinds: KindCount[]; libraries?: LibraryCount[] }
/** `/api/library/health/findings`. */
interface FindingsPage { items: Finding[]; page: number; page_size: number; total: number }

interface Filters extends ListFilters {
  /** '' is every kind. */
  kind: string;
  library_id: string;
  /** What was set aside, instead of what there is to look at. */
  dismissed: boolean;
}

const filtersOf = (query: URLSearchParams): Filters => {
  const kind = query.get('kind') || '';
  return {
    kind: KINDS[kind] ? kind : '',
    library_id: query.get('library_id') || '',
    dismissed: query.get('dismissed') === '1',
    ...listFiltersOf(query),
  };
};
const inAddress = (filters: Filters) => ({
  ...filters,
  dismissed: filters.dismissed ? 1 : '',
  page: filters.page > 1 ? filters.page : '',
});

/** Both at once, as the page's one view asks for them: as two jobs each was cached under its own address, and the page,
 *  whose view is keyed by the two together, found neither. The answer carries the filters it is of: while another is on
 *  its way, what is on screen is still of the ones before. */
async function loadHealth(filters: Filters, signal?: AbortSignal) {
  const [summary, list]: [Summary, FindingsPage] = await Promise.all([
    api.get('/library/health', { library_id: filters.library_id }, { signal }),
    api.get('/library/health/findings', inAddress(filters), { signal }),
  ]);
  return { summary, list, filters };
}
type Health = Awaited<ReturnType<typeof loadHealth>>;

export const prefetchHealth: Prefetch = ({ query, signal }) => [() => loadHealth(filtersOf(query), signal)];

type Change = (changed: Partial<Filters>) => void;

export function HealthSection({ query }: { query: URLSearchParams }) {
  const { filters, change, toPage } = useFilters(filtersOf(query), inAddress);
  const view = useData((signal) => loadHealth(filters, signal), [filters]);

  return (
    <div className="fui-sections__body stack">
      <DataView view={view} className="stack" skeleton={<HealthSkeleton />}>
        {(health) => {
          const { summary, list } = health;
          if (!summary.computed_at) {
            return <EmptyState title={t('pages.health.empty.not_yet_title')}>{t('pages.health.empty.not_yet')}</EmptyState>;
          }
          return (
            <>
              <KindTiles kinds={summary.kinds} filters={filters} onFilter={change} />
              <Controls summary={summary} filters={filters} onFilter={change} />
              <p className="result-count" aria-live="polite">
                {t(health.filters.dismissed ? 'pages.health.count_aside' : 'pages.health.count_open', { count: list.total })}
              </p>
              <Card flush id="health">
                <Paged
                  shown={list.items.length}
                  page={list.page}
                  perPage={list.page_size}
                  total={list.total}
                  onPage={toPage}
                  empty={<NoFindings filters={health.filters} />}
                >
                  <FindingsTable health={health} order={filters} onFilter={change} onChanged={view.reload} />
                </Paged>
              </Card>
              {list.items.some((finding) => finding.kind === 'thin') && (
                <p className="fui-field__help">{t('pages.health.thin_note')}</p>
              )}
            </>
          );
        }}
      </DataView>
    </div>
  );
}

interface FilterProps { filters: Filters; onFilter: Change }

/** How much of each kind there is. Pressed, a tile shows only its own; pressed again, all of them. */
function KindTiles({ kinds, filters, onFilter }: FilterProps & { kinds: KindCount[] }) {
  return (
    <StatTiles className="health-tiles">
      {kinds.map(({ kind, count, wasted_bytes }) => {
        const [label, what] = KINDS[kind] ?? [kind, ''];
        const on = filters.kind === kind;
        const only = t('pages.health.show_only', { kind: label.toLocaleLowerCase(lang()) });
        return (
          <StatTileButton
            key={kind}
            label={label}
            value={num(count)}
            hint={kind === 'copies' && wasted_bytes ? t('pages.health.kept_twice_size', { size: bytes(wasted_bytes) }) : what}
            pressed={on}
            quiet={!count}
            title={on ? t('pages.health.show_every_kind') : only}
            onClick={() => onFilter({ kind: on ? '' : kind, sort: '', dir: '' })}
          />
        );
      })}
    </StatTiles>
  );
}

/** Which library, and whether to look at what was set aside. Each is there only when there is something to choose. */
function Controls({ summary, filters, onFilter }: FilterProps & { summary: Summary }) {
  const libraries = summary.libraries ?? [];
  const aside = summary.kinds.reduce((sum, kind) => sum + kind.dismissed, 0);
  const emptyLibrary = filters.library_id && !libraries.some((library) => library.id === filters.library_id);

  return (
    <div className="filters">
      {(libraries.length > 1 || filters.library_id) && (
        <select
          className="fui-field__input"
          aria-label={t('pages.health.facts.library')}
          value={filters.library_id}
          onChange={(event) => onFilter({ library_id: event.currentTarget.value })}
        >
          <option value="">{t('pages.health.all_libraries')}</option>
          {libraries.map(({ id, name, count }) => (
            <option key={id} value={id}>{`${name || t('pages.health.unlisted_library')} (${num(count)})`}</option>
          ))}
          {emptyLibrary && <option value={filters.library_id}>{t('pages.health.this_library_empty')}</option>}
        </select>
      )}
      {(aside > 0 || filters.dismissed) && (
        <Button
          size="sm"
          variant="ghost"
          aria-pressed={filters.dismissed}
          onClick={() => onFilter({ dismissed: !filters.dismissed })}
        >
          <Icon name={filters.dismissed ? 'chevronLeft' : 'inbox'} size={13} />
          {filters.dismissed ? t('pages.health.back_to_open') : t('pages.health.set_aside_count', { count: aside })}
        </Button>
      )}
    </div>
  );
}

function NoFindings({ filters }: { filters: Filters }) {
  const narrowed = !!(filters.kind || filters.library_id);
  if (filters.dismissed) {
    return (
      <EmptyState title={t('pages.health.empty.aside_title')}>
        {narrowed ? t('pages.health.empty.aside_filtered') : t('pages.health.empty.aside')}
      </EmptyState>
    );
  }
  if (narrowed) return <EmptyState title={t('pages.health.empty.filtered_title')}>{t('pages.health.empty.filtered')}</EmptyState>;
  return <EmptyState title={t('pages.health.empty.clean_title')}>{t('pages.health.empty.clean')}</EmptyState>;
}

interface FindingsTableProps {
  health: Health;
  order: ListFilters;
  onFilter: Change;
  /** One was set aside, or brought back. */
  onChanged: () => unknown;
}

function FindingsTable({ health: { summary, list, filters }, order, onFilter, onChanged }: FindingsTableProps) {
  const libraries = [...(summary.libraries ?? []), ...list.items.flatMap((finding) => finding.libraries ?? [])];
  const names = new Map(libraries.filter((library) => library.name).map((library) => [library.id, library.name!]));
  const mayDismiss = can('manage') && can('see_server');

  return (
    <DataTable
      className="health"
      rows={list.items}
      rowKey={(finding) => finding.key}
      server={{ key: order.sort, dir: order.dir, onSort: (sort, dir) => onFilter({ sort, dir }) }}
      columns={[
        {
          key: 'title',
          header: t('plays_table.title'),
          cell: (finding) => <FindingTitle finding={finding} withKind={!filters.kind} />,
        },
        {
          key: 'what',
          header: t('pages.health.col.what'),
          sort: false,
          className: 'wrap-cell health-what',
          cell: (finding) => (
            <>
              <p>{describe(finding)}</p>
              <Evidence finding={finding} libraryName={(id) => names.get(id ?? '') ?? null} />
              {finding.dismissed && <SetAside note={finding.note}>{setAsideText(finding)}</SetAside>}
            </>
          ),
        },
        filters.kind === 'copies' && {
          key: 'wasted',
          header: t('pages.health.col.kept_twice'),
          align: 'right',
          className: 'mono',
          cell: (finding) => (finding.wasted_bytes ? bytes(finding.wasted_bytes) : <Nothing />),
        },
        {
          key: 'found',
          header: t('pages.health.col.found'),
          className: 'mono nowrap',
          cellProps: (finding) => ({ title: dateTime(finding.found_at) }),
          cell: (finding) => relTime(finding.found_at),
        },
        {
          key: 'actions',
          header: '',
          sort: false,
          className: 'health-actions',
          cell: (finding) => (
            <>
              {mayDismiss && <FindingButton finding={finding} onDone={onChanged} />}
              <OpenInJellyfin compact link={finding.jellyfin_link} />
            </>
          ),
        },
      ]}
    />
  );
}

/** The title a finding is about; with its kind, where the list holds several. */
function FindingTitle({ finding, withKind }: { finding: Finding; withKind: boolean }) {
  const { kind, title, year, libraries = [], removed } = finding;
  const sub = [
    withKind && (KINDS[kind]?.[0] ?? kind),
    year,
    ...libraries.map((library) => library.name || t('pages.health.removed_library')),
    removed && t('pages.health.not_in_jellyfin'),
  ];
  return (
    <div className="title-cell">
      <Poster id={finding.image_item_id} name={title} width={80} size="sm" />
      <div className="play-title">
        <a className="play-title-main" href={`/items/${finding.item_id}`}>{title}</a>
        <div className="play-title-sub">{sub.filter(Boolean).join(' · ')}</div>
      </div>
    </div>
  );
}

function setAsideText({ dismissed_at, dismissed_by }: Finding): string {
  const when = relTime(dismissed_at);
  return dismissed_by ? t('pages.health.set_aside_by', { when, name: dismissed_by }) : t('pages.health.set_aside_when', { when });
}

function FindingButton({ finding, onDone }: { finding: Finding; onDone: () => unknown }) {
  if (finding.dismissed) {
    return (
      <BringBackButton
        finding={finding}
        onDone={onDone}
        busyLabel={t('pages.health.bringing_back')}
        refusal={(error) => t('pages.health.couldnt_bring_back', { error })}
      >
        {t('pages.health.bring_back')}
      </BringBackButton>
    );
  }
  return (
    <Button size="sm" onClick={() => askDismiss({ finding, line: describe(finding), onDone })}>
      <Icon name="check" size={13} />
      {t('pages.health.dismiss_button')}
    </Button>
  );
}

function HealthSkeleton() {
  return (
    <>
      <SkeletonTiles count={Object.keys(KINDS).length} className="health-tiles" />
      <div className="filters"><Skeleton style={{ width: 180, height: 39 }} /></div>
      <p className="result-count">{NO_COUNT_YET}</p>
      <Card flush><SkeletonTable /></Card>
    </>
  );
}
