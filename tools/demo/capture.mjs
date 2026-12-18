// Takes the demo's answers from a running FinStats (tools/demo/update.sh starts one on the QA suite's invented library)
// and writes them into the demo site at OUT, beside the app update.sh has copied there:
//
//   1. a few things the library needs to look lived in (a watchlist, Library health, the server's facts);
//   2. every page of both layouts walked in a headless browser, as alex (an administrator), following every link, with
//      every answer of the API and every picture recorded as the app asked for it;
//   3. the same questions asked again over HTTP for every range of days, every query the previous demo held (so that
//      sorts, pages and other choices made by hand once are not lost), and every play's details;
//   4. what the browser answers itself (data/activity.json, data/search.json), the clock (data/meta.js), the pictures
//      (data/img/, data/img.js), the stylesheets the server puts together, and index.html with the demo's scripts in it.
//
// Every answer is scrubbed of what belongs to this machine (loopback addresses, the data folder, the session) before it
// is written, and the run fails if any of it is left. `verify` instead serves the finished site and opens its pages.
//
//   node capture.mjs            env: BASE ADMIN_TOKEN QA_DATA OUT QA, PREVIOUS (the old site), PORTS (app,jf,arr,sink), PACKAGES (name=dir,...)
//   node capture.mjs verify     env: OUT QA VERIFY_PORT

import crypto from 'node:crypto';
import fs from 'node:fs';
import http from 'node:http';
import path from 'node:path';
import { createRequire } from 'node:module';

const env = (k, fallback) => {
  const v = process.env[k] ?? fallback;
  if (v === undefined) { console.error(`capture.mjs: ${k} is not set`); process.exit(2); }
  return v;
};
const OUT = path.resolve(env('OUT'));
const QA = path.resolve(env('QA'));
const require = createRequire(path.join(QA, 'package.json'));
const puppeteer = require('puppeteer-core');
const BROWSER = process.env.QA_BROWSER || ['/usr/bin/brave-origin', '/usr/bin/chromium', '/usr/bin/google-chrome-stable', '/usr/bin/brave', '/opt/pw-browsers/chromium'].find((p) => fs.existsSync(p));
const TABS = Number(process.env.DEMO_TABS || 6);
const DAYS = ['7', '30', '90', '365', '0'];

/** The folder an API path's answers go in: every segment as a URL writes it, with `~` for `%` (demo.js, `folder`). */
const folder = (p) => p.split('/').map((s) => encodeURIComponent(decodeURIComponent(s)).replace(/%/g, '~')).join('/');
const sha = (x, n) => crypto.createHash('sha256').update(x).digest('hex').slice(0, n);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
/** The query an answer is filed under: as the app asked it, without `v` (a cache-buster the server ignores). */
const queryKey = (search) => { const q = new URLSearchParams(search); q.delete('v'); return q.toString(); };

/** At most `n` of `jobs` at a time. */
async function pool(items, n, job) {
  const queue = [...items];
  await Promise.all(Array.from({ length: Math.min(n, queue.length) }, async () => { while (queue.length) await job(queue.shift()); }));
}

/** A whole page wait, bounded: an await without a limit once held a run for twenty minutes. */
const bounded = (promise, ms) => Promise.race([promise.catch(() => {}), sleep(ms)]);

const launch = () => puppeteer.launch({ executablePath: BROWSER, headless: 'new', args: ['--no-sandbox', '--window-size=1440,900'], defaultViewport: { width: 1440, height: 900 } });

if (process.argv[2] === 'verify') await verify();
else await capture();

// ---------------------------------------------------------------------------------------------------------------- capture

async function capture() {
  const BASE = env('BASE'), TOKEN = env('ADMIN_TOKEN'), DATA = env('QA_DATA'), PREVIOUS = env('PREVIOUS', '');
  const [APP, JF, ARR, SINK] = env('PORTS').split(',');
  const origin = new URL(BASE).origin;
  const cookie = `finstats_session=${TOKEN}`;

  const answers = new Map();    // API path → Map(query → text)
  const pictures = new Map();   // API path → Map(query → file name)
  const files = new Map();      // file name → bytes
  const statics = new Map();    // a path under /assets → bytes

  const SCRUB = [
    [`http://127.0.0.1:${ARR}/sonarr`, 'http://sonarr.home.arpa:8989'], [`http://127.0.0.1:${ARR}/radarr`, 'http://radarr.home.arpa:7878'],
    [`http://127.0.0.1:${ARR}/seerr`, 'http://seerr.home.arpa:5055'], [`http://127.0.0.1:${ARR}`, 'http://arr.home.arpa'],
    [`http://127.0.0.1:${JF}`, 'http://jellyfin.home.arpa:8096'], [`http://127.0.0.1:${SINK}`, 'http://notify.home.arpa'],
    [`http://127.0.0.1:${APP}`, 'https://demo.finstats.no'], [`127.0.0.1:${APP}`, 'demo.finstats.no'],
    [DATA, '/data'], ['127.0.0.1', '192.168.1.10'],
  ];
  /** An answer as the demo may show it: nothing of this machine in it, and no "Open in Jellyfin" to a server that is not there. */
  function scrub(text) {
    for (const [from, to] of SCRUB) text = text.split(from).join(to);
    try {
      const body = JSON.parse(text);
      (function walk(x) {
        if (!x || typeof x !== 'object') return;
        if (!Array.isArray(x)) for (const k of ['jellyfin_details', 'jellyfin_link']) if (k in x) x[k] = null;
        for (const v of Object.values(x)) walk(v);
      })(body);
      return JSON.stringify(body);
    } catch { return null; }
  }

  function keepAnswer(apiPath, search, text) {
    const clean = scrub(text);
    if (clean === null) return false;
    if (!answers.has(apiPath)) answers.set(apiPath, new Map());
    answers.get(apiPath).set(queryKey(search), clean);
    return true;
  }
  function keepPicture(apiPath, search, type, bytes) {
    const ext = { 'image/jpeg': 'jpg', 'image/png': 'png', 'image/webp': 'webp', 'image/svg+xml': 'svg', 'image/gif': 'gif' }[type.split(';')[0]] || 'bin';
    const name = `${sha(bytes, 16)}.${ext}`;
    files.set(name, bytes);
    if (!pictures.has(apiPath)) pictures.set(apiPath, new Map());
    pictures.get(apiPath).set(queryKey(search), name);
  }
  /** Files a response away by what it is: an answer, a picture, a file of the app's. */
  function keep(url, status, type, bytes) {
    if (url.origin !== origin || status !== 200 || !bytes) return;
    const p = decodeURIComponent(url.pathname);
    if (p.startsWith('/api/')) {
      if (type.startsWith('application/json')) keepAnswer(p, url.search, bytes.toString('utf8'));
      else if (type.startsWith('image/')) keepPicture(p, url.search, type, bytes);
    } else if (p.startsWith('/assets/') || p === '/favicon.ico') statics.set(p, bytes);
  }

  async function get(pathAndQuery) {
    try {
      const r = await fetch(origin + pathAndQuery, { headers: { cookie, accept: 'application/json' } });
      const bytes = Buffer.from(await r.arrayBuffer());
      keep(new URL(origin + pathAndQuery), r.status, r.headers.get('content-type') || '', bytes);
      return r.ok ? bytes : null;
    } catch { return null; }
  }
  async function send(method, p, body) {
    const r = await fetch(origin + p, { method, headers: { cookie, origin, 'content-type': 'application/json', accept: 'application/json' }, body: JSON.stringify(body ?? {}) });
    if (!r.ok) throw new Error(`${method} ${p}: ${r.status} ${(await r.text()).slice(0, 200)}`);
    return r.json().catch(() => null);
  }
  const getJson = async (p) => { const b = await get(p); return b ? JSON.parse(b.toString('utf8')) : null; };

  // ---- 1. a library that looks lived in
  console.log('preparing the library');
  const titles = (await getJson('/api/search?q=northern&limit=50'))?.items || [];
  const orbit = (await getJson('/api/search?q=orbit&limit=50'))?.items || [];
  const add = [titles.find((t) => t.name === 'Northern Static'), orbit.find((t) => t.name === 'Low Orbit')].filter(Boolean).map((t) => ({ item_id: t.id }));
  add.push({ kind: 'Movie', tmdb_id: '990077', title: 'A Film Nobody Has Yet', year: new Date().getFullYear() + 1 });
  for (const body of add) await send('POST', '/api/me/watchlist', body).catch((e) => console.log(`  watchlist: ${e.message}`));
  for (const task of ['sync_changes', 'sync_server']) {
    await send('POST', `/api/tasks/${task}/run`).catch((e) => console.log(`  ${task}: ${e.message}`));
    for (let i = 0; i < 120; i++) {
      const t = (await getJson('/api/tasks'))?.tasks?.find((x) => x.id === task);
      if (t && t.state !== 'running' && t.state !== 'queued' && t.finished_at) break;
      await sleep(500);
    }
  }
  await sleep(7000);   // the collector sees the two streams that are playing, and groups them
  answers.clear(); pictures.clear();   // what was asked to get here is asked again below, as the pages ask it

  const at = Date.now();
  const me = await getJson('/api/auth/me');
  const userIds = ((await getJson('/api/users'))?.users || []).map((u) => u.id).filter(Boolean);
  console.log(`  signed in as ${me?.user?.name}; ${userIds.length} people`);

  // ---- 2. every page, in a browser
  const year = new Date().getFullYear();
  const pages = {
    finstats: ['/', '/recap', '/activity', '/together', '/users', '/libraries', '/people', '/playback', '/pipeline', '/server', '/events',
      '/security', '/settings', '/changelog', '/licenses', '/welcome', `/recap?year=${year}`, `/recap?year=${year - 1}`, `/recap?year=${year}&scope=server`,
      ...userIds.flatMap((u) => [`/?user_id=${encodeURIComponent(u)}`, `/playback?user_id=${encodeURIComponent(u)}`, `/security?user_id=${encodeURIComponent(u)}`,
        `/users/${encodeURIComponent(u)}/timeline`, `/users/${encodeURIComponent(u)}/watchlist`, `/recap?user=${encodeURIComponent(u)}`])],
    simple: ['/', '/history', '/libraries', '/users', '/graphs', '/settings', '/changelog', '/licenses'],
  };
  const browser = await launch();
  try {
    for (const [layout, seeds] of Object.entries(pages)) await walk(browser, layout, seeds);
  } finally { await browser.close(); }

  async function walk(browser, layout, seeds) {
    const started = Date.now();
    const seen = new Set(), queue = [];
    const enqueue = (href) => {
      let u; try { u = new URL(href, origin); } catch { return; }
      if (u.origin !== origin) return;
      const p = u.pathname;
      if (/^\/(api|assets|data|u)\//.test(p) || /^\/(login|logout|setup)$/.test(p) || /\.[a-z0-9]+$/i.test(p)) return;
      // Asked for elsewhere: Activity is answered in the browser whatever its filters, and every range of days of every
      // question is asked again below. A seed keeps its query.
      if (!seeding) {
        if (p === '/activity') u.search = '';
        u.searchParams.delete('days');
      }
      const key = p + u.search;
      if (seen.has(key)) return;
      seen.add(key); queue.push(key);
    };
    let seeding = true;
    seeds.forEach(enqueue);
    seeding = false;
    const ctx = await browser.createBrowserContext();
    const tabs = await Promise.all(Array.from({ length: TABS }, async () => {
      const page = await ctx.newPage();
      await page.setCacheEnabled(false);
      await page.setCookie({ name: 'finstats_session', value: TOKEN, url: origin });
      await page.evaluateOnNewDocument((simple) => {
        try { if (simple) localStorage.setItem('finstats.layout', 'simple'); else localStorage.removeItem('finstats.layout'); } catch { /* none */ }
      }, layout === 'simple');
      page.on('response', async (r) => {
        if (r.request().method() !== 'GET') return;
        const url = new URL(r.url());
        if (url.origin !== origin) return;
        const bytes = await r.buffer().catch(() => null);
        keep(url, r.status(), r.headers()['content-type'] || '', bytes);
      });
      return page;
    }));
    let done = 0, busy = 0;
    await Promise.all(tabs.map(async (page) => {
      for (;;) {
        const next = queue.shift();
        if (!next) {
          if (!busy) break;   // nobody can find another link any more
          await sleep(200);
          continue;
        }
        busy++;
        await bounded(page.goto(origin + next, { waitUntil: 'networkidle2', timeout: 30000 }), 31000);
        // Lists that load more as they are scrolled: twice to the bottom.
        if (/\/(timeline|activity|history|people)$/.test(next.split('?')[0])) {
          for (let i = 0; i < 2; i++) { await page.evaluate(() => window.scrollTo(0, document.body.scrollHeight)).catch(() => {}); await bounded(page.waitForNetworkIdle({ idleTime: 400, timeout: 8000 }), 9000); }
        }
        const links = await page.$$eval('a[href]', (as) => as.map((a) => a.getAttribute('href'))).catch(() => []);
        links.forEach(enqueue);
        busy--; done++;
        if (done % 100 === 0) console.log(`  ${layout}: ${done} pages, ${queue.length} to go`);
      }
    }));
    await ctx.close();
    if (process.env.WALK_LOG) fs.writeFileSync(path.join(process.env.WALK_LOG, `walk-${layout}.txt`), [...seen].join('\n') + '\n');
    console.log(`  ${layout}: ${done} pages in ${Math.round((Date.now() - started) / 1000)} s`);
  }

  // ---- 3. the same questions again, over HTTP
  // Ids the previous demo knew under another name (2.5.0 put the server's number in front of every Jellyfin id).
  const known = new Map();
  for (const texts of answers.values()) for (const t of texts.values()) for (const m of t.matchAll(/"(\d+):([0-9a-f]{32})"/g)) known.set(m[2], `${m[1]}:${m[2]}`);
  const renamed = (s) => s.replace(/(^|[^:0-9a-f])([0-9a-f]{32})(?![0-9a-f])/g, (all, before, id) => before + (known.get(id) || id));
  const decodePath = (p) => p.split('/').map((s) => decodeURIComponent(s.replace(/~/g, '%'))).join('/');

  const asked = new Set();
  for (const [p, qs] of answers) for (const q of qs.keys()) asked.add(q ? `${p}?${q}` : p);
  const again = new Set();
  // Every range of days for every question asked with one.
  for (const [p, qs] of answers) for (const q of qs.keys()) {
    const params = new URLSearchParams(q);
    if (!params.has('days')) continue;
    for (const d of DAYS) { params.set('days', d); again.add(`${p}?${params}`); }
  }
  // Every question the previous demo held.
  let previous = 0;
  if (PREVIOUS && fs.existsSync(path.join(PREVIOUS, 'data/api'))) {
    const root = path.join(PREVIOUS, 'data');
    for (const f of fs.readdirSync(path.join(root, 'api'), { recursive: true })) {
      if (path.basename(f) !== '_.json') continue;
      const p = renamed(decodePath('/' + path.join('api', path.dirname(f)).split(path.sep).join('/')));
      if (p === '/api/activity' || p === '/api/search') continue;
      for (const q of Object.keys(JSON.parse(fs.readFileSync(path.join(root, 'api', f), 'utf8')))) { again.add(q ? `${p}?${renamed(q)}` : p); previous++; }
    }
    const img = path.join(root, 'img.js');
    if (fs.existsSync(img)) {
      const text = fs.readFileSync(img, 'utf8');
      const map = JSON.parse(text.slice(text.indexOf('{'), text.lastIndexOf('}') + 1));
      for (const [p, qs] of Object.entries(map)) if (p.startsWith('/api/img/')) for (const q of Object.keys(qs)) { again.add(`${renamed(p)}?${q}`); previous++; }
    }
  }
  for (const a of asked) again.delete(a);
  console.log(`asking ${again.size} questions again (${previous} from the previous demo)`);
  await pool(again, 8, get);

  // ---- 4. what the browser answers itself
  const ranges = {};
  const rows = [];
  let sources = [];
  for (const d of ['0', ...DAYS.filter((d) => d !== '0')]) {
    const ids = [];
    for (let page = 1; ; page++) {
      const r = await getJson(`/api/activity?days=${d}&page=${page}&per_page=200`);
      if (!r || !r.rows.length) break;
      if (d === '0') { rows.push(...r.rows); sources = r.sources; } else ids.push(...r.rows.map((x) => x.id));
      if (page * 200 >= r.total) break;
    }
    if (d !== '0') ranges[d] = ids;
  }
  console.log(`  ${rows.length} plays; their details`);
  await pool(rows.map((r) => `/api/activity/${r.id}`), 8, get);
  const search = { items: new Map(), people: new Map(), users: new Map() };
  for (const c of 'abcdefghijklmnopqrstuvwxyz0123456789') {
    const r = await getJson(`/api/search?q=${c}&limit=500`);
    for (const k of Object.keys(search)) for (const x of r?.[k] || []) search[k].set(x.id, x);
  }
  // Stylesheets the packages hold that nobody's page asked for while it was walked (a look nobody chose): from the server.
  for (const spec of (process.env.PACKAGES || '').split(',').filter(Boolean)) {
    const [name, dir] = spec.split('=');
    const wanted = fs.readdirSync(dir, { recursive: true }).map(String)
      .filter((f) => /\.(css|json)$/.test(f) && !/(^|\/)(node_modules|target|site|gallery|qa|examples|tools|\.git)\//.test(f) && !/package(-lock)?\.json$|tsconfig/.test(f));
    await pool(wanted.map((f) => `/assets/${name}/${f}`).filter((p) => !statics.has(p)), 8, get);
  }
  for (const p of ['/assets/finui.css', '/assets/finmotion.css']) if (!statics.has(p)) await get(p);

  // ---- writing it
  const data = path.join(OUT, 'data');
  fs.rmSync(data, { recursive: true, force: true });
  let written = 0;
  for (const [p, qs] of answers) {
    if (p === '/api/activity' || p === '/api/search') continue;
    const dir = path.join(data, folder(p));
    fs.mkdirSync(dir, { recursive: true });
    const index = {};
    for (const [q, text] of qs) {
      const name = `${sha(text, 12)}.json`;
      fs.writeFileSync(path.join(dir, name), text);
      index[q] = name;
      written++;
    }
    fs.writeFileSync(path.join(dir, '_.json'), JSON.stringify(index));
  }
  const scrubbed = (x) => JSON.parse(scrub(JSON.stringify(x)));
  fs.writeFileSync(path.join(data, 'activity.json'), JSON.stringify(scrubbed({ rows, sources, days: ranges })));
  fs.writeFileSync(path.join(data, 'search.json'), JSON.stringify(scrubbed(Object.fromEntries(Object.entries(search).map(([k, m]) => [k, [...m.values()]])))));
  fs.mkdirSync(path.join(data, 'img'), { recursive: true });
  for (const [name, bytes] of files) fs.writeFileSync(path.join(data, 'img', name), bytes);
  const img = Object.fromEntries([...pictures].map(([p, qs]) => [p, Object.fromEntries(qs)]));
  fs.writeFileSync(path.join(data, 'img.js'), `// Every picture the demo has, by the address the app asks for it at (see assets/js/demo.js).\nwindow.FINSTATS_DEMO_IMG = ${JSON.stringify(img)};\n`);
  fs.writeFileSync(path.join(data, 'meta.js'), `// When the demo's answers were taken: its clock starts here (see assets/js/demo.js).\nwindow.FINSTATS_DEMO = ${JSON.stringify({ at })};\n`);
  for (const [p, bytes] of statics) {
    const f = path.join(OUT, p);
    if (fs.existsSync(f)) continue;   // the app's own files are as the build made them
    fs.mkdirSync(path.dirname(f), { recursive: true });
    fs.writeFileSync(f, bytes);
  }
  console.log(`wrote ${written} answers on ${answers.size} paths, ${files.size} pictures, ${rows.length} plays, ${statics.size} files of the app's`);

  // ---- index.html with the demo in it
  const indexFile = path.join(OUT, 'index.html');
  let html = fs.readFileSync(indexFile, 'utf8');
  const swap = (from, to) => {
    if (!html.includes(from)) { console.error(`index.html has changed shape: no ${JSON.stringify(from)}. Update tools/demo/capture.mjs.`); process.exit(1); }
    html = html.replace(from, to);
  };
  swap('<meta name="robots" content="noindex, nofollow">', '<!-- The demo (tools/demo in FinStats\' repository): its clock, its pictures, and the script that answers in place of a server. -->\n  <script src="/data/meta.js"></script>\n  <script src="/data/img.js"></script>\n  <script src="/assets/js/demo.js"></script>');
  swap('<title>FinStats</title>', '<title>FinStats demo</title>\n  <meta name="description" content="FinStats, playback statistics for Jellyfin: a demo with invented data.">');
  swap('<link rel="stylesheet" href="/assets/app.css">', '<link rel="stylesheet" href="/assets/app.css">\n  <link rel="stylesheet" href="/assets/demo.css">');
  fs.writeFileSync(indexFile, html);
  fs.writeFileSync(path.join(OUT, '404.html'), html);

  // ---- nothing of this machine left
  const leaks = [TOKEN, process.env.USER_TOKEN, DATA, '127.0.0.1', 'localhost:', '/tmp/', 'qa-secret', 'qa-sonarr-key', 'qa-radarr-key', 'qa-seerr-key'].filter(Boolean);
  const bad = [];
  for (const f of fs.readdirSync(data, { recursive: true })) {
    const file = path.join(data, String(f));
    if (!fs.statSync(file).isFile() || file.includes(`${path.sep}img${path.sep}`)) continue;
    const text = fs.readFileSync(file, 'utf8');
    for (const l of leaks) if (text.includes(l)) bad.push(`${f}: ${l}`);
  }
  if (bad.length) { console.error(`what belongs to this machine is in the demo's data:\n  ${bad.slice(0, 20).join('\n  ')}`); process.exit(1); }
}

// ----------------------------------------------------------------------------------------------------------------- verify

/** Serves the finished site as Pages does (404.html for any other path) and opens its pages: none may fail to draw. */
async function verify() {
  const port = Number(env('VERIFY_PORT', '8646'));
  const types = { '.js': 'text/javascript', '.html': 'text/html', '.json': 'application/json', '.css': 'text/css', '.svg': 'image/svg+xml', '.woff2': 'font/woff2', '.jpg': 'image/jpeg', '.png': 'image/png', '.ico': 'image/x-icon' };
  const site = http.createServer((req, res) => {
    let p;
    try { p = path.join(OUT, decodeURIComponent(new URL(req.url, 'http://x').pathname)); } catch { p = ''; }
    const found = p.startsWith(OUT) && fs.existsSync(p) && fs.statSync(p).isFile();
    const file = found ? p : path.join(OUT, '404.html');
    res.writeHead(found ? 200 : 404, { 'content-type': types[path.extname(file)] || 'application/octet-stream' });
    fs.createReadStream(file).pipe(res);
  }).listen(port, '127.0.0.1');
  const origin = `http://127.0.0.1:${port}`;
  const read = (f) => JSON.parse(fs.readFileSync(path.join(OUT, 'data', f), 'utf8'));
  const someOf = (dir, n) => { const d = path.join(OUT, 'data/api', dir); return fs.existsSync(d) ? fs.readdirSync(d).filter((x) => fs.statSync(path.join(d, x)).isDirectory()).slice(0, n).map((x) => `/${dir}/${decodeURIComponent(x.replace(/~/g, '%'))}`) : []; };
  const pages = ['/', '/recap', '/activity', '/together', '/users', '/libraries', '/people', '/playback', '/pipeline', '/server', '/security', '/settings', '/changelog', '/licenses',
    ...someOf('users', 3), ...someOf('libraries', 3), ...someOf('items', 6), ...someOf('people', 3)];
  const simple = ['/', '/history', '/libraries', '/users', '/graphs', ...someOf('items', 2)];
  read('search.json');   // it parses
  const browser = await launch();
  const problems = [];
  let misses = 0, opened = 0;
  try {
    for (const [layout, list] of [['finstats', pages], ['simple', simple]]) {
      const page = await browser.newPage();
      await page.evaluateOnNewDocument((s) => { try { if (s) localStorage.setItem('finstats.layout', 'simple'); else localStorage.removeItem('finstats.layout'); } catch { /* none */ } }, layout === 'simple');
      const errors = [];
      page.on('pageerror', (e) => errors.push(String(e.message || e)));
      page.on('request', (r) => { const u = new URL(r.url()); if (u.origin !== origin && !u.protocol.startsWith('data')) errors.push(`left the site: ${u.href}`); });
      for (const p of list) {
        errors.length = 0;
        await bounded(page.goto(origin + p, { waitUntil: 'networkidle2', timeout: 30000 }), 31000);
        await sleep(400);
        const state = await page.evaluate(() => ({
          path: location.pathname, misses: (window.finstatsDemo?.misses || []).slice(),
          main: !!document.querySelector('main'), mark: !!document.querySelector('.demo-mark'), boot: !!document.querySelector('#app > .boot'),
        })).catch((e) => ({ error: String(e) }));
        opened++;
        misses += state.misses?.length || 0;
        if (state.error || state.boot || !state.main) problems.push(`${layout} ${p}: the page did not draw (${state.error || (state.boot ? 'still booting' : 'no <main>')})`);
        if (!state.error && !state.mark) problems.push(`${layout} ${p}: no "Demo" beside the name`);
        if (state.path && !state.path.startsWith(p.split('?')[0]) && p !== '/events') problems.push(`${layout} ${p}: went to ${state.path}`);
        for (const e of errors) problems.push(`${layout} ${p}: ${e}`);
        for (const m of state.misses || []) console.log(`  no answer: ${layout} ${p} asked ${m}`);
      }
      await page.close();
    }
  } finally { await browser.close(); site.close(); }
  console.log(`opened ${opened} pages; ${misses} questions had no answer`);
  if (problems.length) { console.error(problems.join('\n')); process.exit(1); }
}
