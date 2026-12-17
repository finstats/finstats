// Ids that carry their server. FinStats keeps every id Jellyfin gave it with the server's number in front
// (`1:c41d77aa…`), and that is the id in every answer of the API and in every address of a page. The server does the
// same reading of whatever it is asked (`ids.rs`); this is the page's half: an address saved before ids carried a
// server opens the same page, and Jellyfin itself is sent its own id.

const SERVER = /^[1-9]\d*:/;

/** An id as FinStats keeps it. One without a server is the first server's, as it was when there was only one. */
export function withServer(id: string | number | null | undefined): string {
  const s = String(id ?? '').trim().replace(/-/g, '').toLowerCase();
  return !s || SERVER.test(s) ? s : '1:' + s;
}

/** The id as its own server knows it: for a link into Jellyfin. */
export const bareId = (id: string | null | undefined): string => String(id ?? '').replace(SERVER, '');

/** An id as Jellyfin makes them, kept as FinStats keeps them: a server, then 32 hex digits. */
export const isJellyfinId = (id: unknown): id is string => typeof id === 'string' && /^[1-9]\d*:[0-9a-f]{32}$/.test(id);

/** An id as one segment of a page's address. The colon stays a colon: an address is compared as text in places
 *  (which page the menu marks), and `1%3A…` and `1:…` would be two addresses of one page. */
export const idPath = (id: string): string => encodeURIComponent(id).replace(/%3A/gi, ':');

/** A comma list of ids from an address (`?user_id=a,b`), each as FinStats keeps it. `all` is a word, not an id. */
export const idList = (v: string | null | undefined): string => String(v ?? '').split(',').map((x) => (x === 'all' ? x : withServer(x))).filter(Boolean).join(',');

/** The names an id travels under in a page's address. */
export const ID_QUERIES = ['user_id', 'user', 'library_id', 'libraries', 'item_id', 'series_id'];
