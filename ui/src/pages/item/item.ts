// What `/api/items/{id}` answers, and what is worked out from it for more than one part of the page.

import type { Retention } from '@/components/charts';
import type { Watcher } from '@/components/people';
import type { UpcomingEntry } from '@/components/upcoming';
import type { DailyRow, Stamp } from '@/lib/types';

export interface Item {
  id: string;
  name: string;
  type: string;
  series_id?: string | null;
  series_name?: string | null;
  season_number?: number | null;
  episode_number?: number | null;
  year?: number | null;
  official_rating?: string | null;
  community_rating?: number | null;
  runtime_s?: number | null;
  genres?: string[] | null;
  studios?: string[] | null;
  overview?: string | null;
  has_image?: boolean;
  has_backdrop?: boolean;
  external?: { label?: string; url?: string }[] | null;
  /** Its page in Jellyfin. */
  jellyfin_link?: string | null;
  library_id?: string | null;
  library_name?: string | null;
  date_created?: Stamp | null;
  /** Jellyfin no longer has it. */
  removed?: boolean;

  // Its file.
  path?: string | null;
  container?: string | null;
  size_bytes?: number | null;
  bitrate?: number | null;
  bit_depth?: number | null;
  framerate?: number | string | null;
  video?: string | null;
  audio?: string | null;
  audio_languages?: string[] | null;
  subtitle_languages?: string[] | null;
  original_language?: string | null;
  /** Of a show or a season: how many of its episodes have each language. */
  language_coverage?: { episodes: number; audio?: Language[]; subtitles?: Language[] } | null;

  /** What Sonarr or Radarr expect of it next. */
  upcoming?: UpcomingEntry[] | null;
}

export interface Episode {
  id: string;
  name: string;
  season_number?: number | null;
  episode_number?: number | null;
  plays: number;
  users?: number | null;
  finished?: number | null;
  watch_s: number;
  audio_languages?: string[] | null;
}
export interface Season { name?: string | null; season_number?: number | null; episodes: Episode[] }

export interface Credit { id: string; name: string; kind?: string; role?: string | null; has_image?: boolean }
export interface MarkedPlayed {
  user_id: string;
  user_name?: string | null;
  last_played_at?: Stamp | null;
  is_favorite?: boolean;
}

export interface ItemDetail {
  item: Item;
  totals?: { watch_s?: number; plays?: number; users?: number; last_played_at?: Stamp | null };
  daily?: DailyRow[];
  bucket?: string;
  /** Null under three plays, and for anything without a length. */
  insights?: (Retention & { plays: number; measured: number; estimated: number }) | null;
  seasons?: Season[] | null;
  people?: Credit[] | null;
  watchers?: Watcher[] | null;
  played_by?: MarkedPlayed[] | null;
}

// ---------------------------------------------------------------- languages

/** A language, and how many episodes have it; null for a file, whose every language covers all of it. */
export interface Language { code: string; episodes: number | null }

/** Which languages a title can be played in. For a file, its tracks. For a show or a season, each language with how many
 *  episodes have it: a dub that stops after the first season is what people want to know before they start. */
export interface Languages {
  /** How many episodes there are; null for a file. */
  total: number | null;
  audio: Language[];
  subtitles: Language[];
}

export function languagesOf({ language_coverage: coverage, audio_languages, subtitle_languages }: Item): Languages {
  if (coverage?.episodes) {
    return { total: coverage.episodes, audio: coverage.audio ?? [], subtitles: coverage.subtitles ?? [] };
  }
  const tracks = (codes: string[] | null | undefined) => (codes ?? []).map((code) => ({ code, episodes: null }));
  return { total: null, audio: tracks(audio_languages), subtitles: tracks(subtitle_languages) };
}

/** Some episodes lack it. */
export const isPartial = ({ total }: Languages, language: Language) => total != null && language.episodes! < total;

// A long show can have two dozen subtitle languages. The head of the page names the first few, the most complete first,
// and the Languages card has all of them: named up there, they pushed the artwork down a screen.
const FEW = 3;
export const firstOf = (languages: Language[]) => (languages.length <= FEW + 1 ? languages : languages.slice(0, FEW));

/** The head of the page cannot say it all. */
export const needsCard = (languages: Languages) =>
  [languages.audio, languages.subtitles].some((list) =>
    firstOf(list).length < list.length || list.some((language) => isPartial(languages, language)));
