// A library, as the pages about libraries name it and show it.

import { type ReactNode, useState } from 'react';
import { api, imgItem } from '@/lib/api';
import { t } from '@/lib/i18n';
import { during, type Period } from '@/lib/period';
import type { DailyRow, Stamp, TopRow } from '@/lib/types';

export interface Library {
  id: string;
  name: string;
  collection_type?: string | null;
  item_count?: number;
  series_count?: number;
  episode_count?: number;
  size_bytes?: number | null;
  plays: number;
  watch_s: number;
  last_played_at?: Stamp | null;
  /** Jellyfin no longer has it; its history stays. */
  removed?: boolean;
}

export interface LibraryItem {
  id: string;
  name: string;
  sub?: string | null;
  year?: number | null;
  image_item_id?: string | null;
  date_created?: Stamp | null;
}

export interface LibraryAnswer {
  library: Library;
  daily?: DailyRow[];
  bucket?: string;
  top?: TopRow[];
  recently_added?: LibraryItem[];
}

export const loadLibrary = (id: string, period: Period, signal: AbortSignal): Promise<LibraryAnswer> =>
  api.get(`/libraries/${encodeURIComponent(id)}`, during(period), { signal });

/** For sorting: one Jellyfin no longer has goes after those it has. */
export const removedLast = (a: Library, b: Library) => Number(!!a.removed) - Number(!!b.removed);

const KINDS = ['movies', 'tvshows', 'music', 'musicvideos', 'homevideos', 'books', 'boxsets', 'mixed'];

/** "Movies", "Shows"; a kind FinStats has no word for is a library. */
export const kindLabel = ({ collection_type: type }: Library): string =>
  (type && KINDS.includes(type) ? t(`pages.libraries.kind.${type}`) : t('pages.libraries.library'));

/** "12 series · 340 episodes". */
export function contents(library: Library): string {
  if (library.collection_type === 'music') return t('terms.track', { count: library.item_count });
  if (library.collection_type !== 'tvshows') return t('pages.libraries.items', { count: library.item_count });
  const series = t('pages.libraries.series', { count: library.series_count });
  return `${series} · ${t('terms.episode', { count: library.episode_count })}`;
}

export interface LibraryArtProps {
  library: Library;
  /** The width of the picture asked for, in px. */
  width: number;
  className: string;
  /** What stands there when Jellyfin has no picture of it. */
  fallback?: ReactNode;
}

/** The picture Jellyfin shows for a library on its home screen. One that Jellyfin no longer has is not asked for. */
export function LibraryArt({ library, width, className, fallback = null }: LibraryArtProps) {
  const [missing, setMissing] = useState(false);
  if (missing || library.removed) return fallback;
  return (
    <img
      className={className}
      src={imgItem(library.id, width)}
      alt=""
      loading="lazy"
      decoding="async"
      onError={() => setMissing(true)}
    />
  );
}
