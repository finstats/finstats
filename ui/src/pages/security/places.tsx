// The map, what a press on it opens, and the same places as a table.

import { type Ref, useMemo, useState } from 'react';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { DataTable } from '@/components/ui/data-table';
import { EmptyChart } from '@/components/ui/empty';
import { Icon } from '@/components/ui/icon';
import { WorldMap, type WorldMapHandle } from '@/components/world-map';
import { dateTime, duration, num, relTime } from '@/lib/format';
import { t } from '@/lib/i18n';
import { mapPoints, type SecurityPoint } from '@/pages/security/map-points';
import { namesText, placeName, type SecurityOverview, type WatchedPlace } from '@/pages/security/overview';

export function MapCard({ overview, map }: { overview: SecurityOverview; map: Ref<WorldMapHandle> }) {
  const points = useMemo(() => mapPoints(overview), [overview]);
  const [pickedId, setPickedId] = useState<string | null>(null);
  const picked = points.find((point) => point.id === pickedId);

  return (
    <Card
      title={t('pages.security.map_title')}
      sub={overview.home_known ? t('pages.security.map_sub') : t('pages.security.map_sub_no_home')}
    >
      {points.length ? (
        <>
          <WorldMap
            ref={map}
            points={points}
            countries={overview.countries.map((country) => country.code ?? '')}
            onPick={(point) => setPickedId(point.id)}
          />
          <div className="picked-slot">
            {picked && <Picked point={picked} onClose={() => setPickedId(null)} />}
          </div>
        </>
      ) : <EmptyChart>{t('pages.security.map_empty')}</EmptyChart>}
    </Card>
  );
}

function Picked({ point, onClose }: { point: SecurityPoint; onClose: () => void }) {
  return (
    <div className="picked" role="status">
      <div className="picked-head">
        <strong>{point.label}</strong>
        <Button variant="icon" aria-label={t('pages.security.close_place')} onClick={onClose}>
          <Icon name="x" size={14} />
        </Button>
      </div>
      {point.details}
    </div>
  );
}

export function PlacesCard({ places, onShow }: { places: WatchedPlace[]; onShow: (place: WatchedPlace) => void }) {
  return (
    <Card flush title={t('pages.security.places_title')}>
      <DataTable
        wrapHeads
        className="places-table"
        rows={places}
        rowKey={(place) => place.label}
        empty={<EmptyChart small>{t('pages.security.nothing_in_range')}</EmptyChart>}
        columns={[
          {
            key: 'place',
            header: t('pages.security.col.place'),
            cell: (place) => (
              <span className="place-cell">
                <Icon name={place.home ? 'home' : 'globe'} size={13} />
                {placeName(place)}
              </span>
            ),
          },
          {
            key: 'people',
            header: t('pages.security.col.people'),
            value: (place) => place.users.length,
            cell: (place) => namesText(place.users),
          },
          { key: 'plays', header: t('pages.security.col.plays'), className: 'mono', cell: (place) => num(place.plays) },
          {
            key: 'watched',
            header: t('terms.watch_time'),
            className: 'mono',
            value: (place) => place.watch_s,
            cell: (place) => duration(place.watch_s),
          },
          { key: 'sign_ins', header: t('pages.security.col.sign_ins'), className: 'mono', cell: (place) => num(place.sign_ins) },
          {
            key: 'seen',
            header: t('pages.security.col.last_seen'),
            className: 'mono nowrap',
            value: (place) => place.last_seen,
            cellProps: (place) => ({ title: dateTime(place.last_seen) }),
            cell: (place) => relTime(place.last_seen),
          },
          {
            key: 'map',
            header: <span className="sr-only">{t('pages.security.col.map')}</span>,
            sort: false,
            cell: (place) => (
              <Button
                size="sm"
                variant="ghost"
                aria-label={t('pages.security.show_place_on_map', { place: place.label })}
                onClick={() => onShow(place)}
              >
                <Icon name="compass" size={13} />
              </Button>
            ),
          },
        ]}
      />
    </Card>
  );
}
