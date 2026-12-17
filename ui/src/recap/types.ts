// What `GET /api/recap` answers: one person's year, or the whole server's.

/** 'YYYY-MM-DD'. */
type Day = string;

/** A title by its name and picture, and how much of it there was. */
export interface Title {
  id?: string | null;
  name?: string | null;
  /** The year it was made, or a track's artist. */
  sub?: string | null;
  image_item_id?: string | null;
  /** false once it is no longer in the library. */
  item_exists?: boolean;
  watch_s: number;
  plays?: number;
  episodes?: number | null;
}

/** A title as the story names one in passing. */
export type TitleRef = Pick<Title, 'id' | 'name' | 'sub' | 'image_item_id'>;

export interface Person {
  id: string;
  name: string;
  has_image?: boolean;
  watch_s: number;
  titles: number;
}

export interface Month {
  /** 'YYYY-MM'. */
  month: string;
  watch_s: number;
  top?: TitleRef | null;
}

/** Plays and watch time of something with a name: a genre, an app. */
export interface Named {
  name: string;
  plays: number;
  watch_s: number;
}

export interface Records {
  biggest_day?: { date: Day; plays: number; watch_s: number } | null;
  biggest_binge?: {
    date: Day;
    episodes: number;
    watch_s: number;
    series_name?: string | null;
    image_item_id?: string | null;
  } | null;
  longest_streak?: { days: number; from: Day; to: Day } | null;
  longest_play?: { date?: Day | null; duration_s: number; name?: string | null; image_item_id?: string | null } | null;
  most_rewatched?: { name?: string | null; plays: number; image_item_id?: string | null } | null;
  first_play?: { at: number; item_id?: string | null; name?: string | null; image_item_id?: string | null } | null;
  oldest_title?: { name?: string | null; year?: number | null; image_item_id?: string | null } | null;
}

export interface Totals {
  plays: number;
  watch_s: number;
  distinct_items: number;
  active_days: number;
  series_count: number;
  episodes: number;
  episode_watch_s: number;
  movies: number;
  movie_watch_s: number;
  tracks: number;
  track_watch_s: number;
}

export interface Together {
  evenings: number;
  together_s: number;
  share?: number | null;
  top_title?: (TitleRef & { evenings: number }) | null;
  /** One person's year only: who they watched with. */
  companions?: { user_id: string; user_name: string; has_image?: boolean; evenings: number }[];
  /** The server's year only. */
  people_in_company?: number;
}

export interface Finished {
  count: number;
  series: (TitleRef & { episodes: number; finished_on: Day })[];
  dropped_count: number;
  dropped: (TitleRef & { seen: number; total: number })[];
}

export interface Requests {
  made: number;
  available: number;
  watched: number;
  top: { title: string; item_id?: string | null; image_item_id?: string | null }[];
}

/** Part of a decade: "the late 2010s". */
export interface Era {
  decade: number;
  part: 'early' | 'mid' | 'late';
}

export interface PlayedShow extends Title {
  first_day?: Day | null;
  days: number;
  weeks_in_a_row: number;
  /** January is 1. */
  best_month?: number | null;
  /** Plays in each month, January first. */
  months: number[];
}

export interface PlayedPerson extends Person {
  first_day?: Day | null;
  days?: number | null;
  weeks_in_a_row?: number | null;
  /** Minutes in each month, January first. */
  months: number[];
  top_title?: TitleRef | null;
  /** Where this viewer stands among everybody who saw them; null for who may not know. */
  place?: { position: number; of: number } | null;
}

export interface PastYear {
  year: number;
  watch_s: number;
  show?: Title | null;
  movie?: Title | null;
}

/** What "Play your year" shows and the page does not. */
export interface PlayedYear {
  shows: PlayedShow[];
  movies: Title[];
  genres: (Named & { top_title?: TitleRef | null })[];
  genres_count: number;
  people: PlayedPerson[];
  people_count: number;
  /** The average year the titles were made in, and the same at the year's start and end. */
  era?: (Era & { year: number; from?: Era | null; to?: Era | null; oldest?: (TitleRef & { year: number }) | null }) | null;
  new_shows: (TitleRef & { first_at: number })[];
  /** The titles whose posters hang on the countdown's wall. */
  wall: string[];
  past: PastYear[];
}

export interface Recap {
  /** Every year there are plays from. */
  years: number[];
  year: number | 'last12';
  /** The period's start, in seconds since 1970. */
  from: number;
  /** The year is not over yet. */
  in_progress?: boolean;
  scope: { kind?: 'server'; user_id?: string | null; user_name?: string | null; server_name?: string | null };
  empty: boolean;
  totals: Totals;
  rank?: { position: number; of: number; share?: number | null } | null;
  top_series: Title[];
  top_movies: Title[];
  top_tracks: Title[];
  top_genres: Named[];
  genres?: { count: number; watch_s: number } | null;
  people: { actors: (Person & { top_title?: string | null })[]; directors: (Person & { top_title?: string | null })[] };
  rewatch?: { rewatches: number; share: number } | null;
  days: { date: Day; plays: number; watch_s: number }[];
  months: Month[];
  /** Seconds in each hour of the day. */
  hours: number[];
  /** Seconds in each day of the week, Monday first. */
  weekdays: number[];
  persona?: { key: string; title?: string; line?: string } | null;
  records: Records;
  discovery?: { new_series: number; one_and_done: TitleRef[]; finished_movies: number; finished_episodes: number } | null;
  together?: Together | null;
  finished?: Finished | null;
  requests?: Requests | null;
  /** The year before, to compare with. */
  versus?: { year: number; plays: number; watch_s: number } | null;
  /** Left out of the server's year. */
  clients?: Named[];
  /** The chapters there are cards of; null when the year is too thin for any. */
  story?: string[] | null;
  play?: PlayedYear | null;
}
