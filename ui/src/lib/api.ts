// Thin fetch wrapper for the FinStats API (see the HTTP API page, docs/finstats/api.md in github.com/finstats/docs).

import { t, lang } from './i18n';

export class ApiError extends Error {
  status: number;
  field: string | null;
  /** `field`: the form field the server says the error is about, where it says one. */
  constructor(status: number, message: string, field: string | null = null) {
    super(message);
    this.status = status;
    this.field = field;
  }
}

export type Params = Record<string, string | number | boolean | null | undefined>;
interface Options { signal?: AbortSignal; quiet401?: boolean }
interface Request extends Options { body?: unknown; params?: Params | null }

let onUnauthorized = () => {};
export function setUnauthorizedHandler(fn: () => void): void { onUnauthorized = fn; }

export function qs(params?: Params | null): string {
  const p = new URLSearchParams();
  for (const [k, v] of Object.entries(params || {})) {
    if (v == null || v === '' || v === false) continue;
    p.set(k, String(v));
  }
  const str = p.toString();
  return str ? '?' + str : '';
}

// ---- view cache (stale-while-revalidate)
// A view is identified by the GET requests it makes. useData() records those while it calls a
// page's loader, so the same page with the same filters finds its last result again and can
// paint it at once while fresh data loads. Memory only; cleared whenever the signed-in user changes.
let recording: string[] | null = null;
const viewCache = new Map<string, unknown>();
const VIEW_CACHE_MAX = 150; // a view is a few kB of JSON; the warm-up alone remembers around 35
export function recordRequests<T>(fn: () => T): { result: T; key: string } {
  const urls: string[] = [];
  recording = urls;
  try { return { result: fn(), key: urls.join('\n') }; } finally { recording = null; }
}
export const viewCacheGet = (key: string | null) => (key ? viewCache.get(key) : undefined);
export function viewCacheSet(key: string | null, data: unknown): void {
  if (!key) return;
  viewCache.delete(key); // re-insert: Map order doubles as least-recently-used order
  viewCache.set(key, data);
  if (viewCache.size > VIEW_CACHE_MAX) viewCache.delete(viewCache.keys().next().value!);
}
const cleared = new Set<() => void>();
/** Told whenever what is remembered is thrown away (sign-out, any write). */
export function onViewCacheCleared(fn: () => void): void { cleared.add(fn); }
export function clearViewCache(): void {
  viewCache.clear();
  for (const fn of cleared) fn();
}

// GETs made ahead of being asked for (recognised by their AbortSignal: the prefetcher's, and a page's other ranges) can be
// joined: a page that asks for the same address while one is on its way waits for that answer instead of asking again. Only those:
// joining a page's own request would tie the newcomer to a signal that dies with the page before it.
const shared = new WeakSet<AbortSignal>();
const inflight = new Map<string, Promise<any>>();
export function shareRequestsOf(signal: AbortSignal): void { shared.add(signal); }

function request(method: string, path: string, { body, signal, params, quiet401 = false }: Request = {}): Promise<any> {
  if (method === 'GET' && recording) recording.push(path + qs(params));
  else if (method !== 'GET') clearViewCache(); // something was changed; what we remember may be wrong
  if (method !== 'GET') return send(method, path, { body, signal, params, quiet401 });
  const url = path + qs(params);
  // Joined, but only for the answer: if the prefetch is called off (a write clears everything), a page that
  // still wants it asks for itself, rather than taking that abort for its own and drawing nothing.
  const joined = inflight.get(url);
  if (joined) {
    return joined.catch((e) => {
      if (isAbort(e) && !(signal && signal.aborted)) return send(method, path, { body, signal, params, quiet401 });
      throw e;
    });
  }
  const sent = send(method, path, { body, signal, params, quiet401 });
  if (signal && shared.has(signal)) {
    inflight.set(url, sent);
    const done = () => { if (inflight.get(url) === sent) inflight.delete(url); };
    sent.then(done, done);
  }
  return sent;
}

async function send(method: string, path: string, { body, signal, params, quiet401 = false }: Request = {}): Promise<any> {
  // The language this page reads in, so what the server answers in words is in it too.
  const headers: Record<string, string> = { Accept: 'application/json', 'Accept-Language': lang(), 'X-FinStats-Language': lang() };
  const init: RequestInit = { method, signal, credentials: 'same-origin', headers };
  if (body !== undefined) {
    headers['Content-Type'] = 'application/json';
    init.body = JSON.stringify(body);
  }
  let res;
  try {
    res = await fetch('/api' + path + qs(params), init);
  } catch (e) {
    if (isAbort(e)) throw e;
    throw new ApiError(0, t('errors.unreachable'));
  }
  let data = null;
  const text = await res.text();
  if (text) { try { data = JSON.parse(text); } catch { data = null; } }
  if (!res.ok) {
    const err = new ApiError(res.status, (data && data.error) || t('errors.request_failed', { status: res.status }), (data && data.field) || null);
    if (res.status === 401 && !quiet401) onUnauthorized();
    throw err;
  }
  return data;
}

export const api = {
  get: (path: string, params?: Params | null, opts?: Options) => request('GET', path, { params, ...opts }),
  post: (path: string, body?: unknown, opts?: Options) => request('POST', path, { body: body ?? {}, ...opts }),
  put: (path: string, body?: unknown, opts?: Options) => request('PUT', path, { body, ...opts }),
  del: (path: string, opts?: Options) => request('DELETE', path, opts),
};

export const isAbort = (e: unknown): boolean => (e as Error | null)?.name === 'AbortError';

/**
 * For secondary data a page can live without (newer endpoints, optional cards):
 * resolves to null on failure instead of taking the whole page down. Aborts and
 * expired sessions still propagate.
 */
export function soft<T>(promise: Promise<T>): Promise<T | null> {
  return promise.catch((e) => { if (isAbort(e) || e.status === 401) throw e; return null; });
}

// `v=3`: up to 2.0.3 a picture was sent to be kept for a week without asking again, and `v=2`, an earlier step of
// 2.0.4, still sent a person's portrait that way, so at its old address a browser would go on showing a picture
// replaced in Jellyfin. Since 2.0.4 every picture FinStats knows the tag of is asked for every time (ETag); the
// server ignores `v`.
export const imgItem = (id: string, w = 120, kind = 'primary') => `/api/img/item/${encodeURIComponent(id)}?kind=${kind}&w=${w}&v=3`;
export const imgUser = (id: string, w = 96) => `/api/img/user/${encodeURIComponent(id)}?w=${w}&v=3`;

/**
 * Raw-body upload with progress (fetch can't report upload progress).
 * Returns {promise, abort}.
 */
export function uploadRaw(path: string, file: Blob, onProgress: (share: number, loaded: number, total: number) => void): { promise: Promise<any>; abort: () => void } {
  const xhr = new XMLHttpRequest();
  const promise = new Promise<any>((resolve, reject) => {
    xhr.open('POST', '/api' + path);
    xhr.setRequestHeader('Content-Type', 'application/octet-stream');
    xhr.setRequestHeader('Accept', 'application/json');
    xhr.setRequestHeader('Accept-Language', lang());
    xhr.setRequestHeader('X-FinStats-Language', lang());
    xhr.upload.onprogress = (e) => { if (e.lengthComputable) onProgress(e.loaded / e.total, e.loaded, e.total); };
    xhr.onload = () => {
      let data = null;
      try { data = JSON.parse(xhr.responseText); } catch { /* not json */ }
      if (xhr.status >= 200 && xhr.status < 300) resolve(data);
      else reject(new ApiError(xhr.status, (data && data.error) || t('errors.upload_failed', { status: xhr.status })));
    };
    xhr.onerror = () => reject(new ApiError(0, t('errors.upload_interrupted')));
    xhr.onabort = () => reject(new ApiError(-1, t('errors.upload_cancelled')));
    xhr.send(file);
  });
  return { promise, abort: () => xhr.abort() };
}
