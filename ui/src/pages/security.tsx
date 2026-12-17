// /security: where people watch from, and what does not add up.

import { useRef } from 'react';
import { BucketList } from '@/components/charts';
import { FilterBar } from '@/components/filters';
import { Card } from '@/components/ui/card';
import { PageHeader } from '@/components/ui/page-header';
import { SkeletonCard, SkeletonTiles } from '@/components/ui/skeleton';
import { StatTile, StatTiles } from '@/components/ui/stat-tile';
import { countryName, type WorldMapHandle, WorldMapSkeleton } from '@/components/world-map';
import { api } from '@/lib/api';
import { DataView, useData } from '@/lib/data';
import { pageOf, useFilters } from '@/lib/filters';
import { dateOnly, num } from '@/lib/format';
import { useTitle } from '@/lib/hooks';
import { t } from '@/lib/i18n';
import type { PageProps, Prefetch } from '@/lib/router';
import { can, rangeLong, readDays, saveDays } from '@/lib/state';
import { ALERT_STATUSES, AlertsCard, type AlertStatus } from '@/pages/security/alerts';
import { NoDatabase } from '@/pages/security/no-database';
import type { AlertList, SecurityOverview } from '@/pages/security/overview';
import { MapCard, PlacesCard } from '@/pages/security/places';

const ALERTS_PER_PAGE = 5;

interface Filters {
  days: number;
  userId: string;
  /** Which alerts are listed, and the page of them. */
  status: AlertStatus;
  page: number;
}

const filtersOf = (query: URLSearchParams): Filters => ({
  days: readDays(query),
  userId: query.get('user_id') || '',
  status: ALERT_STATUSES.find((status) => status === query.get('alerts')) ?? 'open',
  page: pageOf(query),
});
const inAddress = ({ days, userId, status }: Filters) => ({ days, user_id: userId, alerts: status === 'open' ? '' : status });

/** The answer carries the filters it is of: while another is on its way, what is on screen is still of the ones before. */
async function loadSecurity(filters: Filters, signal?: AbortSignal) {
  const { days, userId, status, page } = filters;
  const [overview, alerts]: [SecurityOverview, AlertList] = await Promise.all([
    api.get('/security', { days, user_id: userId }, { signal }),
    api.get('/security/alerts', { status, user_id: userId, page, per_page: ALERTS_PER_PAGE }, { signal }),
  ]);
  return { overview, alerts, filters };
}

export const prefetchSecurity: Prefetch = ({ query, signal }) => [() => loadSecurity(filtersOf(query), signal)];

export function SecurityPage({ query }: PageProps) {
  useTitle(t('nav.security'));
  const { filters, change } = useFilters(filtersOf(query), inAddress);
  const view = useData((signal) => loadSecurity(filters, signal), [filters]);
  const map = useRef<WorldMapHandle>(null);
  const show: WorldMapHandle['show'] = (places, options) => map.current?.show(places, options);

  function changeDays(days: number) {
    saveDays(days);
    change({ days, page: filters.page });   // the alerts are of any time, so their page stays
  }

  return (
    <>
      <PageHeader title={t('nav.security')} sub={t('pages.security.page_sub')} />
      <FilterBar days={filters.days} onDays={changeDays} userId={filters.userId} onUser={(userId) => change({ userId })} />
      <DataView view={view} className="stack" skeleton={<SecuritySkeleton />}>
        {({ overview, alerts, filters: shown }) => {
          if (!overview.database) return <NoDatabase canManage={overview.can_manage} onDownloaded={view.reload} />;
          return (
            <>
              <Figures overview={overview} days={shown.days} ofEverybody={!shown.userId} />
              <MapCard overview={overview} map={map} />
              <AlertsCard
                alerts={alerts}
                status={filters.status}
                listed={shown.status}
                onStatus={(status) => change({ status })}
                ofEverybody={!shown.userId}
                canManage={overview.can_manage}
                onPage={(page) => change({ page })}
                onChanged={view.reload}
                onShow={show}
              />
              <div className="grid-heat">
                <PlacesCard places={overview.places} onShow={(place) => show([place])} />
                <CountriesCard countries={overview.countries} />
              </div>
              <Attribution overview={overview} />
            </>
          );
        }}
      </DataView>
    </>
  );
}

function Figures({ overview, days, ofEverybody }: { overview: SecurityOverview; days: number; ofEverybody: boolean }) {
  const { open_alerts: open, countries, places, failed } = overview;
  const range = rangeLong(days);
  const away = places.filter((place) => !place.home).length;
  return (
    <StatTiles>
      <StatTile
        label={t('pages.security.tile.open_alerts')}
        value={num(open)}
        hint={open ? t('pages.security.tile.waiting') : t('pages.security.tile.all_clear')}
      />
      <StatTile label={t('pages.security.tile.countries')} value={num(countries.length)} hint={range} />
      <StatTile label={t('pages.security.tile.places_away')} value={num(away)} hint={range} />
      {can('see_server') && ofEverybody && (
        <StatTile
          label={t('pages.security.tile.failed_outside')}
          value={num(failed.reduce((sum, place) => sum + place.attempts, 0))}
          hint={range}
        />
      )}
    </StatTiles>
  );
}

function CountriesCard({ countries }: { countries: SecurityOverview['countries'] }) {
  return (
    <Card title={t('pages.security.countries_title')} sub={t('pages.security.countries_sub')}>
      <BucketList
        buckets={countries.map(({ code, name, plays }) => ({ name: countryName(code, name), plays }))}
        watch={false}
        empty={t('pages.security.nothing_in_range')}
      />
    </Card>
  );
}

/** Whose data the places and the outlines are, as their licences ask. */
function Attribution({ overview: { database, addresses_without_place: unplaced } }: { overview: SecurityOverview }) {
  if (!database) return null;
  return (
    <p className="attribution">
      {database.dbip && (
        <><a href="https://db-ip.com" target="_blank" rel="noopener noreferrer">IP Geolocation by DB-IP</a> · </>
      )}
      {t('pages.security.database_built', { kind: database.kind, date: dateOnly(database.built_at) })}
      {!!unplaced && ` · ${t('pages.security.addresses_without_place', { count: unplaced })}`}
      {` · ${t('pages.security.map_outlines')}`}
    </p>
  );
}

function SecuritySkeleton() {
  return (
    <>
      <SkeletonTiles />
      <Card title={t('pages.security.map_title')} sub={t('pages.security.map_sub')}><WorldMapSkeleton /></Card>
      <SkeletonCard height={360} />
    </>
  );
}
