// How Simple mode draws numbers and apps: a duration as hours and minutes (41:18), a bitrate in Mbps or kbps, and an app
// as a coloured tile by the kind of client it is, an icon of FinUI's own rather than anybody's logo.

import { Tile, type TileProps } from '@/components/ui/tile-stat';
import type { IconName } from '@/finui/icons';
import { t } from '@/lib/i18n';

type Figure = number | null | undefined;
const wholeMinutes = (seconds: Figure) => Math.floor(Math.max(0, Number(seconds) || 0) / 60);

/** Hours and minutes, as a classic stats home writes a duration: 41:18. */
export function hoursMinutes(seconds: Figure): string {
  const minutes = wholeMinutes(seconds);
  return `${Math.floor(minutes / 60)}:${String(minutes % 60).padStart(2, '0')}`;
}

/** "42 mins". */
export const minutesText = (seconds: Figure) => t('simple.platform.mins', { minutes: Math.round((Number(seconds) || 0) / 60) });

/** A long duration as a table writes it: "75 days 0 hrs 20 mins", the larger units only when they are there. */
export function longDuration(seconds: Figure): string {
  const total = wholeMinutes(seconds);
  const days = Math.floor(total / 1440), hours = Math.floor((total % 1440) / 60), minutes = total % 60;
  if (days) return t('simple.platform.days_hrs_mins', { days, hours, minutes });
  if (hours) return t('simple.platform.hrs_mins', { hours, minutes });
  return t('simple.platform.mins', { minutes });
}

type Look = Pick<TileProps, 'icon' | 'tone'>;
const TELEVISION = /android ?tv|google ?tv|roku|fire ?tv|tizen|webos|kodi|xbox|playstation|apple ?tv|tvos|chromecast|living room/;
/** The first that an app's name fits says what kind of client it is. */
const CLIENTS: [names: RegExp, look: Look][] = [
  [TELEVISION, { icon: 'tv', tone: 'accent' }],
  [/android/, { icon: 'smartphone', tone: 'good' }],
  [/ios|iphone|ipad|swiftfin|infuse/, { icon: 'smartphone', tone: 'series-4' }],
  [/web|chrome|firefox|safari|edge|browser/, { icon: 'globe', tone: 'critical' }],
  [/finamp|music|audio|symfonium|feishin|amperfy/, { icon: 'music', tone: 'neutral' }],
];
const COMPUTER: Look = { icon: 'monitor', tone: 'neutral' };

/** An app's tile. */
export function ClientTile({ client, size = 48 }: { client: string | null | undefined; size?: number }) {
  const name = (client ?? '').toLowerCase();
  const look = CLIENTS.find(([names]) => names.test(name))?.[1] ?? COMPUTER;
  return <Tile {...look} size={size} label={client || t('simple.platform.unknown_app')} />;
}

const LIBRARY_ICON: Record<string, IconName> = {
  movies: 'film',
  tvshows: 'tv',
  music: 'music',
  books: 'book',
  musicvideos: 'video',
  homevideos: 'camera',
};
/** A library's icon, by what it holds. */
export const libraryIcon = (type: string | null | undefined): IconName => LIBRARY_ICON[type ?? ''] ?? 'library';

const MEDIA_ICON: Record<string, IconName> = { Movie: 'film', Episode: 'tv', Audio: 'music' };
/** The kind of a title, as the small icon before its name in a table. */
export const mediaIcon = (type: string | null | undefined): IconName => MEDIA_ICON[type ?? ''] ?? 'play';
