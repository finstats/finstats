// Builds the web UI: the TSX in src/, with FinUI and FinMotion, into plain modules in web/assets/js/, which the FinStats
// binary holds. It is written as React and runs on Preact, under React's name (a fraction of the size).
//
//   npm run build     once, minified: before `cargo build`
//   npm run dev       again at every change; a debug FinStats reads the files from disk, so refresh the page
//   npm run check     the types
//
// FinUI and FinMotion are Cargo dependencies by commit. The folders Cargo has them in are linked into .linked/, so the
// components bundled here and the stylesheets the server sends are always the same commit, named once in Cargo.toml.
//
// OUT=<folder> builds somewhere else than web/assets/js/, to try something beside what a server is reading.

import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const here = import.meta.dirname;
const root = path.dirname(here);
const out = path.resolve(process.env.OUT || path.join(root, 'web/assets/js'));
const watch = process.argv.includes('--watch');
const made = new Map();   // the files of each of the two builds below

function stop(why) {
  console.error(why);
  process.exit(1);
}

link();
if (process.argv.includes('--links')) process.exit(0);

const { build, context } = await import('esbuild').catch((e) => {
  if (e.code !== 'ERR_MODULE_NOT_FOUND') throw e;
  stop('The packages this is built with are not installed: run `npm ci` in ui/ first.');
});

const shared = {
  absWorkingDir: here,
  bundle: true,
  write: false,   // put() does
  outdir: out,
  target: 'es2023',
  minify: !watch,
  sourcemap: watch && 'inline',
  preserveSymlinks: true,
  legalComments: 'none',
  jsx: 'automatic',
  logLevel: 'info',
  define: { 'process.env.NODE_ENV': watch ? '"development"' : '"production"' },
  // React is Preact, for FinUI and FinMotion too.
  alias: {
    react: 'preact/compat',
    'react/jsx-runtime': 'preact/jsx-runtime',
    'react-dom': 'preact/compat',
    'react-dom/client': 'preact/compat/client',
  },
};
const pages = {
  ...shared,
  entryPoints: { main: 'src/main.ts', public: 'src/public/profile.tsx' },
  format: 'esm',
  splitting: true,
  chunkNames: 'chunks/[name]-[hash]',   // kept by browsers for good (web.rs, `kept`), so the name has to say the content
  plugins: [put('pages')],
};
// theme.js holds up the first paint and update.js is the whole update screen: each a script of its own, sharing no chunk.
const alone = {
  ...shared,
  entryPoints: { theme: 'src/theme.ts', update: 'src/update.ts' },
  format: 'iife',
  plugins: [put('alone')],
};

if (watch) {
  for (const options of [pages, alone]) await (await context(options)).watch();
} else {
  await Promise.all([build(pages), build(alone)]).catch(() => process.exit(1));   // esbuild has said what is wrong
}

/** Links FinUI and FinMotion from where Cargo has them. */
function link() {
  const { packages } = JSON.parse(metadata());
  fs.mkdirSync(path.join(here, '.linked'), { recursive: true });
  for (const name of ['finui', 'finmotion']) {
    const folder = path.dirname(packages.find((p) => p.name === name).manifest_path);
    const link = path.join(here, '.linked', name);
    if (fs.existsSync(link) && fs.readlinkSync(link) === folder) continue;
    fs.rmSync(link, { force: true });
    fs.symlinkSync(folder, link, 'dir');
  }
}

function metadata() {
  try {
    return execFileSync('cargo', ['metadata', '--format-version', '1', '--locked'], {
      cwd: root,
      maxBuffer: 64 << 20,
      stdio: ['ignore', 'pipe', 'inherit'],
    });
  } catch (e) {
    if (e.code === 'ENOENT') stop('Cargo is not installed, and it is what fetches FinUI and FinMotion: install Rust (https://rustup.rs) first.');
    stop('Cargo could not say where FinUI and FinMotion are: what it said is above.');
  }
}

/**
 * Puts what a build made in the folder, so that a server reading it meanwhile always finds a whole UI: the chunks first,
 * under their new names, then the files that name them, and last goes what no build made. One that fails changes nothing.
 */
function put(name) {
  const onEnd = ({ errors, outputFiles }) => {
    if (errors.length) return;
    made.set(name, outputFiles.map((f) => f.path));
    const isChunk = (f) => path.basename(path.dirname(f.path)) === 'chunks';
    const entriesLast = outputFiles.toSorted((a, b) => isChunk(b) - isChunk(a));
    for (const f of entriesLast) write(f.path, f.contents);
    if (made.size === 2) sweep(new Set([...made.values()].flat()));
  };
  return { name: 'put', setup: (build) => build.onEnd(onEnd) };
}

/** A file is replaced in one go, and left alone when nothing in it changed. */
function write(file, contents) {
  if (fs.existsSync(file) && fs.readFileSync(file).equals(contents)) return;
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(`${file}.part`, contents);
  fs.renameSync(`${file}.part`, file);
}

function sweep(keep) {
  for (const found of fs.readdirSync(out, { recursive: true, withFileTypes: true })) {
    const file = path.join(found.parentPath, found.name);
    if (found.isFile() && !keep.has(file)) fs.rmSync(file, { force: true });
  }
}
