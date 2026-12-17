// What `/api/security` and `/api/security/alerts` answer, and the words for it.

import { countryName } from '@/components/world-map/countries';
import type { Place } from '@/components/world-map/geometry';
import { duration, num } from '@/lib/format';
import { t } from '@/lib/i18n';
import type { Stamp } from '@/lib/types';

interface PersonThere { id: string; name: string; plays: number; sign_ins?: number }
export interface WatchedPlace extends Place {
  label: string;
  /** The network FinStats itself is on. */
  home: boolean;
  plays: number;
  sign_ins: number;
  /** How many addresses, for those who may know. */
  addresses?: number;
  watch_s: number;
  last_seen: Stamp;
  users: PersonThere[];
}
export interface FailedPlace extends Place { label: string; attempts: number; last_at: Stamp; events: string[] }
export interface LivePlace extends Place {
  user_id: string;
  user_name: string;
  place: string;
  home: boolean;
  item_name: string;
  series_name?: string | null;
  device_name?: string | null;
}

export interface SecurityOverview {
  /** The geolocation database; nothing until there is one. */
  database?: { kind: string; built_at: Stamp; dbip?: boolean } | null;
  can_manage: boolean;
  home_known: boolean;
  open_alerts: number;
  countries: { code?: string | null; name: string; plays: number }[];
  places: WatchedPlace[];
  failed: FailedPlace[];
  now_playing: LivePlace[];
  addresses_without_place?: number;
}

/** One end of a journey. */
export interface Sighting extends Place { at: Stamp; place: string; what: string; home?: boolean; ip?: string | null }
interface Suspicion {
  /** Where they were seen, and for a journey where from. */
  from?: Sighting;
  to?: Sighting;
  country?: string | null;
  country_code?: string | null;
  /** How many countries they were seen in before. */
  known?: number;
  /** For a journey: in two places at once, or between them faster than anybody travels. */
  overlap?: boolean;
  distance_km?: number;
  gap_s?: number;
  speed_kmh?: number;
}
export interface Alert {
  id: number;
  kind: string;
  severity: string;
  at: Stamp;
  user_id: string;
  user_name: string;
  has_image?: boolean;
  details: Suspicion;
  resolved_at?: Stamp | null;
  resolved_by?: string | null;
  note?: string | null;
  /** The pair of places no longer reports. */
  muted?: boolean;
}
export interface AlertList { rows: Alert[]; page: number; per_page: number; total: number; open: number }

export interface Journey extends Suspicion { from: Sighting; to: Sighting }
/** The two ends of an impossible journey; nothing for another kind of alert. */
export const journeyOf = ({ kind, details }: Alert): Journey | null =>
  kind === 'impossible_travel' && details.from && details.to ? (details as Journey) : null;

// ---------------------------------------------------------------- words

function gapText(seconds: number): string {
  if (seconds < 90) return t('pages.security.gap_seconds', { count: Math.max(1, Math.round(seconds)) });
  if (seconds < 5400) return t('pages.security.gap_minutes', { count: Math.round(seconds / 60) });
  return duration(seconds);
}

/** "913 km in 40 min, which is 1,370 km/h". */
export function travelText({ overlap, distance_km, gap_s = 0, speed_kmh }: Suspicion): string {
  const distance = t('pages.security.km', { distance: num(distance_km) });
  return overlap
    ? t('pages.security.travel_overlap', { distance })
    : t('pages.security.travel_speed', { distance, gap: gapText(gap_s), speed: num(speed_kmh) });
}

export const countryOf = (details: Suspicion): string => countryName(details.country_code, details.country);

export const placeName = (place: WatchedPlace): string =>
  place.home ? t('pages.security.home_place', { place: place.label }) : place.label;

/** "alice, bob, carol +2". */
export const namesText = (people: PersonThere[]): string =>
  people.slice(0, 3).map((person) => person.name).join(', ') + (people.length > 3 ? ` +${people.length - 3}` : '');
