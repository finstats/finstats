// The demo: FinStats with no server behind it. A classic script in <head>, so all of it is in place before the
// first module runs. It is the only script of the demo's own: the app beside it is FinStats' as it ships, unchanged.
//
// Every answer the API gave while tools/demo/update.sh walked an instance built from invented data is a file under
// data/api/<path>/, and data/api/<path>/_.json lists the query strings it was asked with. A GET is answered from
// there (the very same query, else the nearest one that names the same ids); anything else is refused, since there
// is nothing to change. The clock stands where it stood when the answers were taken, and moves on from there, so
// "last 30 days" and "2 minutes ago" read as they did.
(() => {
  const DEMO = window.FINSTATS_DEMO;
  const REFUSED = 'This is a demo with invented data, so nothing here can be changed. Run FinStats on your own server to try it.';
  const misses = [];   // what the demo had no answer for: tools/demo/update.sh counts them after a run

  /** The folder an API path's answers are in: every segment as a URL writes it, with `~` for `%` (ids hold a colon). */
  const folder = (path) => path.split('/').map((s) => encodeURIComponent(decodeURIComponent(s)).replace(/%/g, '~')).join('/');

  // ---- the clock: the moment the answers were taken, moving at the speed of the real one
  const RealDate = Date;
  const offset = DEMO.at - RealDate.now();
  class DemoDate extends RealDate {
    constructor(...a) { if (a.length) super(...a); else super(RealDate.now() + offset); }
    static now() { return RealDate.now() + offset; }
  }
  window.Date = DemoDate;
  const since = () => (RealDate.now() + offset - DEMO.at) / 1000;   // seconds the demo has been open

  // ---- pictures: synchronous, because an <img> is given its address in one go
  const IMG = window.FINSTATS_DEMO_IMG || {};
  function picture(path, search) {
    const got = IMG[decodeURIComponent(path)];
    const q = new URLSearchParams(search);
    q.delete('v');
    if (!got) return '/data/img/none';
    const exact = got[q.toString()];
    if (exact) return `/data/img/${exact}`;
    if (!path.startsWith('/api/img/')) return '/data/img/none';   // a recap card is somebody's, not any
    // Another width of the same picture: the smallest one at least as wide, else the widest.
    const want = Number(q.get('w') || 0), kind = q.get('kind');
    const options = Object.entries(got).map(([k, f]) => { const p = new URLSearchParams(k); return { w: Number(p.get('w') || 0), kind: p.get('kind'), f }; })
      .filter((o) => o.kind === kind).sort((a, b) => a.w - b.w);
    const pick = options.find((o) => o.w >= want) || options[options.length - 1];
    return pick ? `/data/img/${pick.f}` : '/data/img/none';
  }
  function rewrite(value) {
    if (typeof value !== 'string' || !value.startsWith('/api/')) return value;
    const u = new URL(value, location.origin);
    return picture(u.pathname, u.search);
  }
  for (const [Cls, prop] of [[HTMLAnchorElement, 'href'], [HTMLImageElement, 'src'], [HTMLLinkElement, 'href'], [HTMLSourceElement, 'src']]) {
    const d = Object.getOwnPropertyDescriptor(Cls.prototype, prop);
    Object.defineProperty(Cls.prototype, prop, { ...d, set(v) { d.set.call(this, rewrite(v)); } });
  }
  const setAttribute = Element.prototype.setAttribute;
  Element.prototype.setAttribute = function (name, value) {
    const n = String(name).toLowerCase();
    return setAttribute.call(this, name, n === 'href' || n === 'src' || n === 'xlink:href' ? rewrite(value) : value);
  };

  // ---- the API
  const realFetch = window.fetch.bind(window);
  const json = (status, body) => new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } });
  const lists = new Map();
  const listOf = (path) => {
    if (!lists.has(path)) lists.set(path, realFetch(`/data${folder(path)}/_.json`).then((r) => (r.ok ? r.json() : {})).catch(() => ({})));
    return lists.get(path);
  };

  // The nearest query string the answer was taken for. Ids must be the same ones (another title's plays are not
  // these); everything else counts one point per parameter that agrees.
  function nearest(queries, search) {
    const want = new URLSearchParams(search);
    want.delete('v');
    const key = want.toString();
    if (key in queries) return queries[key];
    let best = null, score = -Infinity;
    for (const [k, file] of Object.entries(queries)) {
      const have = new URLSearchParams(k);
      let s = 0, ok = true;
      const keys = new Set([...want.keys(), ...have.keys()]);
      for (const p of keys) {
        const a = want.get(p), b = have.get(p);
        if (a === b) s += 2;
        else if (/(^|_)ids?$|^q$|^year$|^scope$|^user$/.test(p)) { ok = false; break; }
        else if (a == null || b == null) s -= 1;
        else s -= 0.5;
      }
      if (ok && s > score) { score = s; best = file; }
    }
    return best;
  }

  const norm = (s) => String(s || '').normalize('NFD').replace(/[̀-ͯ]/g, '').toLowerCase().replace(/[^\p{L}\p{N}.:]+/gu, ' ').trim();
  const wordsOf = (q) => norm(q).split(' ').filter(Boolean);
  /** Every word somewhere in one of the fields, as the server's word-by-word search has it. */
  const matches = (words, fields) => { const text = norm(fields.filter((x) => x != null).join(' ')); return words.every((w) => text.includes(w)); };

  const TYPES = ['Movie', 'Series', 'MusicAlbum', 'Audio'];
  let corpus = null;
  async function search(params) {
    corpus = corpus || realFetch('/data/search.json').then((r) => r.json());
    const all = await corpus;
    const words = wordsOf(params.get('q'));
    const limit = Number(params.get('limit') || 12);
    const hits = (list, name) => (words.length ? list.filter((x) => { const t = norm(name(x)).split(' '); return words.every((w) => t.some((x2) => x2.startsWith(w))); }) : []).slice(0, limit);
    return { items: hits(all.items.filter((i) => TYPES.includes(i.type)), (i) => i.name), people: hits(all.people, (p) => p.name), users: hits(all.users, (u) => u.name) };
  }

  // Plays that are running keep running: their position moves on with the clock, round to the start at the end.
  function playing(body) {
    const s = since();
    for (const x of body.sessions || []) {
      if (x.is_paused || !x.runtime_s) continue;
      x.position_s = Math.floor((x.position_s + s) % x.runtime_s);
      if (x.watched_s != null) x.watched_s = Math.floor(x.watched_s + s);
    }
    return body;
  }

  // ---- Activity: every play is in data/activity.json, so its filters, sorts and pages all work here, as the
  // server's (stats.rs, `activity`) do. `days` holds which plays each range took in, as the server counted them.
  let history_ = null;
  const CHARTED = ['Movie', 'Episode', 'Audio'];
  const SEEN_AT = 0.8;   // playback::SEEN_AT: far enough into a play to count as seen
  const SORTS = {
    when: (p) => p.ended_at, user: (p) => (p.user_name || '').toLowerCase(), title: (p) => (p.series_name || p.item_name || '').toLowerCase(),
    watched: (p) => p.duration_s, progress: (p) => p.completion, client: (p) => (p.client || '').toLowerCase(), method: (p) => p.play_method, ip: (p) => p.remote_ip,
  };
  async function activity(params) {
    history_ = history_ || realFetch('/data/activity.json').then((r) => r.json()).then((h) => ({ ...h, sets: Object.fromEntries(Object.entries(h.days).map(([d, ids]) => [d, new Set(ids)])) }));
    const h = await history_;
    const many = (k) => (params.get(k) || '').split(',').map((x) => x.trim()).filter(Boolean);
    const days = params.get('days') || '30', inRange = h.sets[days];
    const methods = many('method'), types = many('type'), sources = many('source'), words = wordsOf(params.get('q'));
    const [item, series, user, library] = ['item_id', 'series_id', 'user_id', 'library_id'].map((k) => params.get(k) || '');
    const deleted = params.get('deleted') === '1', watched = params.get('watched') === '1';
    let rows = deleted ? [] : h.rows.filter((p) => (!inRange || inRange.has(p.id))
      && (!user || p.user_id === user) && (!item || p.item_id === item) && (!series || p.series_id === series)
      && (!library || p.library_id === library) && (!watched || (p.completion || 0) >= SEEN_AT)
      && (!methods.length || methods.includes(p.play_method)) && (!sources.length || sources.includes(p.source))
      && (!types.length || types.includes(p.item_type) || (types.includes('Other') && !CHARTED.includes(p.item_type)))
      && (!words.length || matches(words, [p.item_name, p.series_name, p.user_name, p.client, p.device_name, p.remote_ip])));
    const key = SORTS[params.get('sort')], asc = params.get('dir') === 'asc';
    const cmp = (a, b) => (a < b ? -1 : a > b ? 1 : 0);
    rows = rows.slice().sort((a, b) => {
      if (key) {
        const x = key(a), y = key(b);
        if ((x == null) !== (y == null)) return x == null ? 1 : -1;
        const c = cmp(x, y) * (asc ? 1 : -1);
        if (c) return c;
      }
      return cmp(b.ended_at, a.ended_at) || b.id - a.id;
    });
    const page = Math.max(1, Number(params.get('page')) || 1), per = Math.min(200, Math.max(1, Number(params.get('per_page')) || 50));
    return { total: rows.length, page, per_page: per, rows: rows.slice((page - 1) * per, page * per), sources: h.sources, in_trash: 0 };
  }

  // A list searched with words nobody asked for while the answers were taken: the same list without them, narrowed here.
  const LISTS = ['items', 'rows', 'events', 'titles', 'entries'];
  function narrowed(body, words) {
    for (const k of LISTS) {
      if (!Array.isArray(body[k])) continue;
      const before = body[k].length;
      body[k] = body[k].filter((x) => matches(words, Object.values(x).filter((v) => typeof v === 'string')));
      if (typeof body.total === 'number') body.total -= before - body[k].length;
    }
    return body;
  }

  async function answer(method, path, search_) {
    if (method !== 'GET' && method !== 'HEAD') return json(403, { error: REFUSED });
    const params = new URLSearchParams(search_);
    if (path === '/api/search') return json(200, await search(params));
    if (path === '/api/activity') return json(200, await activity(params));
    const queries = await listOf(path);
    let file = nearest(queries, search_), words = [];
    if (!file && params.get('q')) {
      words = wordsOf(params.get('q'));
      params.delete('q');
      file = nearest(queries, params.toString());
    }
    const r = file && (await realFetch(`/data${folder(path)}/${file}`));
    if (!r || !r.ok) {
      misses.push(path + search_);
      return json(404, { error: 'The demo has no answer for this.' });
    }
    let body = await r.json();
    if (words.length) body = narrowed(body, words);
    if (path === '/api/now-playing') body = playing(body);
    return json(200, body);
  }

  window.fetch = (input, init = {}) => {
    const url = new URL(typeof input === 'string' || input instanceof URL ? String(input) : input.url, location.href);
    if (url.origin !== location.origin || !url.pathname.startsWith('/api/')) return realFetch(input, init);
    const method = String(init.method || (input instanceof Request ? input.method : 'GET')).toUpperCase();
    const signal = init.signal || (input instanceof Request ? input.signal : null);
    if (signal && signal.aborted) return Promise.reject(new DOMException('Aborted', 'AbortError'));
    return answer(method, url.pathname, url.search);
  };

  // ---- uploads (an import, a restore) go by XMLHttpRequest, for their progress: refused, as every other change is.
  const RealXHR = window.XMLHttpRequest;
  class DemoXHR extends RealXHR {
    open(method, url, ...rest) {
      this.demo = new URL(url, location.href).pathname.startsWith('/api/');
      if (!this.demo) super.open(method, url, ...rest);
    }
    setRequestHeader(...a) { if (!this.demo) super.setRequestHeader(...a); }
    send(body) {
      if (!this.demo) return super.send(body);
      setTimeout(() => { if (this.onload) this.onload(new ProgressEvent('load')); this.dispatchEvent(new ProgressEvent('load')); });
    }
    abort() { if (!this.demo) super.abort(); }
    get readyState() { return this.demo ? 4 : super.readyState; }
    get status() { return this.demo ? 403 : super.status; }
    get responseText() { return this.demo ? JSON.stringify({ error: REFUSED }) : super.responseText; }
  }
  window.XMLHttpRequest = DemoXHR;

  // ---- the live channel: there is no server to keep a socket open to, so it is refused at once and the pages ask
  // every few seconds instead, as they do behind a proxy that does not pass WebSockets on (lib/live.ts).
  const RealWebSocket = window.WebSocket;
  window.WebSocket = function (url, protocols) {
    if (new URL(url, location.href).pathname.startsWith('/api/')) throw new DOMException('The demo has no live channel.', 'NotSupportedError');
    return new RealWebSocket(url, protocols);
  };
  Object.assign(window.WebSocket, RealWebSocket);
  window.WebSocket.prototype = RealWebSocket.prototype;

  // ---- the word "Demo" beside the name, wherever the app writes it as its brand (the sidebar, a phone's top bar,
  // the Tautulli-style layout's bar). Written again if a page draws the name anew.
  function mark() {
    for (const a of document.querySelectorAll('a[href="/"]')) {
      if (a.querySelector('.demo-mark') || !/^\s*FinStats\s*$/.test(a.textContent || '')) continue;
      const m = document.createElement('span');
      m.className = 'demo-mark';
      m.title = 'Everything here is invented. Nothing can be changed.';
      m.textContent = 'Demo';
      a.append(m);
    }
  }
  new MutationObserver(mark).observe(document.documentElement, { childList: true, subtree: true });

  window.finstatsDemo = { misses };
})();
