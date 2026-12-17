// What the API answers, where more than one page reads it. Only the fields a page uses are named here; the whole of it
// is the HTTP API page in the documentation. A figure nobody measured is null, or is left out.

/** Seconds since 1970. */
export type Stamp = number;

/** The title a play or a stream is of. */
interface Watched {
  item_id: string;
  item_name: string;
  item_type?: string | null;
  series_id?: string | null;
  series_name?: string | null;
  season_number?: number | null;
  episode_number?: number | null;
  /** Whose poster stands for it: the show's, for an episode. */
  image_item_id?: string | null;
  runtime_s?: number | null;
}

/** Who watched, on what, from where. */
interface Watcher {
  user_id: string;
  user_name: string;
  client?: string | null;
  device_name?: string | null;
  /** Only for who may see addresses. */
  remote_ip?: string | null;
  is_local?: boolean | null;
}

export interface Transcode {
  is_video_direct?: boolean;
  is_audio_direct?: boolean;
  video_codec?: string | null;
  audio_codec?: string | null;
  audio_channels?: number | null;
  width?: number | null;
  height?: number | null;
  container?: string | null;
  bitrate?: number | null;
  hw_accel?: string | null;
  /** How far the conversion has come, from 0 to 1. */
  progress?: number | null;
  reasons?: string[] | null;
}

/** One play, as a row of a list. */
export interface Play extends Watched, Watcher {
  id: number;
  /** false once its title is no longer in the library. */
  item_exists?: boolean;
  started_at: Stamp;
  ended_at?: Stamp | null;
  /** It is still going on. */
  active?: boolean;
  duration_s: number;
  position_s?: number | null;
  /** How much of it was watched, from 0 to 1. */
  completion?: number | null;
  play_method?: string | null;
  /** How many were watching together, counting this one. */
  group_size?: number | null;
}

export interface PlayEvent {
  kind?: string;
  at: Stamp;
  position_s?: number | null;
  detail?: string | null;
}

/** One play with everything known about it: `/api/activity/{id}`. */
export interface PlayDetails extends Play {
  /** The tracker that recorded it: `live` is FinStats itself. */
  source?: string | null;
  paused_s?: number | null;
  start_position_s?: number | null;
  pause_count?: number | null;
  seek_count?: number | null;
  app_version?: string | null;
  device_id?: string | null;
  watched_with?: { user_id: string; user_name: string }[];
  container?: string | null;
  bitrate?: number | null;
  video?: string | null;
  video_codec?: string | null;
  video_range?: string | null;
  width?: number | null;
  height?: number | null;
  bit_depth?: number | null;
  audio?: string | null;
  audio_codec?: string | null;
  audio_channels?: number | null;
  audio_language?: string | null;
  subtitle?: string | null;
  subtitle_codec?: string | null;
  subtitle_language?: string | null;
  transcode?: Transcode | null;
  events?: PlayEvent[];
}

/** One stream going on now: `/api/now-playing`. */
export interface Session extends Watched, Watcher {
  key: string;
  position_s?: number | null;
  watched_s?: number | null;
  is_paused?: boolean;
  play_method?: string | null;
  user_has_image?: boolean;
  container?: string | null;
  video?: string | null;
  audio?: string | null;
  subtitle?: string | null;
  bitrate?: number | null;
  transcode?: Transcode | null;
  /** Who else is watching it at the same time; the server names only a few of `size`. */
  group?: { size: number; with?: { user_id?: string; user_name: string }[] } | null;
}

/** Plays and watch time of something with a name: a play method, a client, a genre. */
export interface Bucket {
  name: string;
  plays?: number | null;
  watch_s?: number | null;
}

/** Files of one sort in the library. */
export interface FileBucket {
  name: string;
  count?: number | null;
  size_bytes?: number | null;
}

/** One day, week or month of plays. `by_type` is [plays, seconds] of each media type. */
export interface DailyRow {
  /** Its first day, 'YYYY-MM-DD'. */
  date: string;
  plays?: number | null;
  watch_s?: number | null;
  by_type?: Record<string, [plays: number, watch_s: number]>;
}

/** Plays and watch time for each hour of each day of the week, Monday first. */
export interface HeatmapData {
  plays?: number[][];
  watch_s?: number[][];
}

/** A row of `/api/stats/top`: a title, a person or a library, by how much it was watched. */
export interface TopRow {
  id?: string | null;
  name: string;
  sub?: string | null;
  users?: number | null;
  plays?: number | null;
  watch_s?: number | null;
  image_item_id?: string | null;
  item_exists?: boolean;
  has_backdrop?: boolean;
  has_image?: boolean;
}

export interface FailedLogin {
  date: Stamp;
  overview?: string | null;
  user_name?: string | null;
}

/** `/api/stats/insights`. */
export interface Insights {
  concurrency?: {
    peak?: number | null;
    peak_at?: Stamp | null;
    peak_transcodes?: number;
    peak_direct_streams?: number;
    peak_direct_plays?: number;
  } | null;
  data_bytes?: number | null;
  network?: Bucket[];
  genres?: Bucket[];
  completion?: Bucket[];
  failed_logins?: FailedLogin[];
  [more: string]: any;
}

interface Member { user_id: string; user_name: string; has_image?: boolean }
export interface TogetherTitle { id: string; name: string; image_item_id?: string | null; sessions: number; together_s: number }

/** `/api/stats/groups`: who watches together. */
export interface Groups {
  totals?: { sessions: number; together_s: number; people: number } | null;
  /** Each person's share of their watch time spent in company. */
  people?: { user_id: string; share?: number | null; [more: string]: any }[];
  companions?: { members: Member[]; sessions: number; together_s: number }[];
  titles?: TogetherTitle[];
  [more: string]: any;
}
