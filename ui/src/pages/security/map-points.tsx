// The dots of the Security map: where people watched, where sign-ins failed, and who is playing now. Each with what it
// says when it is pointed at, and what opens under the map when it is pressed.

import type { ReactNode } from 'react';
import { counted } from '@/components/charts';
import { Avatar } from '@/components/media';
import { type MapPoint, PlaceTip } from '@/components/world-map';
import { duration, relTime } from '@/lib/format';
import { t } from '@/lib/i18n';
import { can } from '@/lib/state';
import {
  type FailedPlace, type LivePlace, namesText, placeName, type SecurityOverview, type WatchedPlace,
} from '@/pages/security/overview';

export interface SecurityPoint extends MapPoint {
  details: ReactNode;
}

export const mapPoints = ({ places, failed, now_playing }: SecurityOverview): SecurityPoint[] => [
  ...places.map(watchedPoint),
  ...failed.map(failedPoint),
  ...now_playing.map(livePoint),
];

function watchedPoint(place: WatchedPlace): SecurityPoint {
  const { home, label, latitude, longitude, plays, sign_ins, users, last_seen } = place;
  return {
    id: `place ${label}`,
    kind: home ? 'home' : 'remote',
    latitude,
    longitude,
    weight: plays + sign_ins,
    label: placeName(place),
    tip: (
      <PlaceTip
        title={home ? t('pages.security.home_tip', { place: label }) : label}
        rows={[
          counted('terms.play', plays),
          sign_ins > 0 && counted('pages.security.sign_ins', sign_ins),
          [namesText(users), ''],
          [relTime(last_seen), t('pages.security.last_seen_tip')],
        ]}
      />
    ),
    details: <WhoWasThere place={place} />,
  };
}

function failedPoint(place: FailedPlace): SecurityPoint {
  const { label, latitude, longitude, attempts, last_at } = place;
  return {
    id: `failed ${label}`,
    kind: 'failed',
    latitude,
    longitude,
    weight: attempts,
    label,
    tip: (
      <PlaceTip
        title={label}
        rows={[
          counted('pages.security.failed_sign_ins', attempts),
          [relTime(last_at), t('pages.security.last_attempt')],
        ]}
      />
    ),
    details: <WhatWasTried place={place} />,
  };
}

function livePoint(stream: LivePlace): SecurityPoint {
  const { user_id, user_name, place, home, device_name, latitude, longitude } = stream;
  const title = titleOf(stream);
  return {
    id: `live ${user_id} ${device_name} ${title}`,
    kind: 'live',
    latitude,
    longitude,
    weight: 1,
    label: t('pages.security.user_in_place', { user: user_name, place }),
    tip: (
      <PlaceTip
        title={t('pages.security.user_playing_now', { user: user_name })}
        rows={[[title, ''], [home ? t('pages.security.home') : place, device_name || '']]}
      />
    ),
    details: (
      <p className="fui-field__help">
        {device_name
          ? t('pages.security.live_playing_on', { user: user_name, title, device: device_name })
          : t('pages.security.live_playing', { user: user_name, title })}
      </p>
    ),
  };
}

const titleOf = ({ series_name, item_name }: LivePlace) => (series_name ? `${series_name} · ${item_name}` : item_name);

// ---------------------------------------------------------------- under the map

function WhoWasThere({ place: { plays, watch_s, last_seen, sign_ins, addresses, users } }: { place: WatchedPlace }) {
  const about = {
    plays: t('terms.play', { count: plays }),
    time: duration(watch_s),
    when: relTime(last_seen),
    sign_ins: t('pages.security.sign_ins', { count: sign_ins }),
    addresses: t('pages.security.addresses', { count: addresses ?? 0 }),
  };
  return (
    <>
      <p className="fui-field__help">
        {t(`pages.security.place_summary${sign_ins ? '_sign_ins' : ''}${addresses ? '_addresses' : ''}`, about)}
      </p>
      <ul className="picked-list">
        {users.map((user) => (
          <li key={user.id}>
            <a className="user-cell" href={`/users/${user.id}`}>
              <Avatar id={user.id} name={user.name} size={20} />
              {user.name}
            </a>
            <span className="mono muted">
              {t('terms.play', { count: user.plays })}
              {!!user.sign_ins && ` · ${t('pages.security.sign_ins', { count: user.sign_ins })}`}
            </span>
          </li>
        ))}
      </ul>
    </>
  );
}

function WhatWasTried({ place: { attempts, last_at, events } }: { place: FailedPlace }) {
  return (
    <>
      <p className="fui-field__help">{t('pages.security.failed_summary', { count: attempts, when: relTime(last_at) })}</p>
      <ul className="picked-list">
        {events.map((event, i) => <li key={i}>{event}</li>)}
      </ul>
      {can('see_server') && (
        <a href="/server/log?type=AuthenticationFailed">{t('pages.security.open_server_log')}</a>
      )}
    </>
  );
}
