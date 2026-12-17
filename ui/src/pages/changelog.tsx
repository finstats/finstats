// Patch notes: every release, newest first, straight from CHANGELOG.md, drawn a chunk at a time (lib/changelog-chunks):
// the newest few at once, the rest as the reader gets near it or goes to it by the list of versions.

import { memo, type MutableRefObject, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { ChangelogGap } from '@/components/changelog-gap';
import { Chip } from '@/components/ui/chip';
import { EmptyState } from '@/components/ui/empty';
import { Icon } from '@/components/ui/icon';
import { JumpBar } from '@/components/ui/jump-bar';
import { PageHeader } from '@/components/ui/page-header';
import { SkeletonBlock } from '@/components/ui/skeleton';
import { cn } from '@/finui/cn';
import type { IconName } from '@/finui/icons';
import {
  type Changelog, type Chunks, type Gap, loadChangelog, nameVersion, type Part, type Release, useChunks, type Version, versionNamed,
} from '@/lib/changelog-chunks';
import { days, kindName, longDate, NoteText } from '@/lib/changelog-text';
import { DataView, useData } from '@/lib/data';
import { useListener, useTitle } from '@/lib/hooks';
import { t } from '@/lib/i18n';
import { markVersionSeen } from '@/lib/state';
import { stillMotion } from '@/finui/use-overlay';

export { prefetchChangelog } from '@/lib/changelog-chunks';

/** Releases of one minor series (0.7.0 … 0.7.3). */
interface Series {
  key: string;
  releases: Version[];
  /** What it was about, from its x.y.0 release; else from its newest. */
  about: string;
  /** A title line carries no full stop, so it is taken whole; anything that is a sentence gives only its first, so a
   *  headline is never an introduction cut off. */
  headline: string;
}

/** The releases in their series, newest series first. */
function seriesOf(versions: Version[]): Series[] {
  const groups = new Map<string, Version[]>();
  for (const v of versions) {
    const key = v.version.split('.').slice(0, 2).join('.');
    groups.set(key, [...(groups.get(key) ?? []), v]);
  }
  return [...groups].map(([key, releases]) => {
    const about = (releases.at(-1)!.summary || releases[0]!.summary || '').trim();
    return { key, releases, about, headline: /^.+?[.!?](?=\s|$)/.exec(about)?.[0] ?? about };
  });
}

/** What the list of notes is made of: a series with what stands in it, or a stretch not yet told between two. */
type Stretch = { series: Series; parts: Part[]; gap?: undefined } | { gap: Gap; series?: undefined };

/** What is not told yet stands where it will be: after the last release drawn of its series when it is the rest of one,
 *  before the first when it is the start of one, and between two series otherwise. */
function stretchesOf(parts: Part[], versions: Version[], seriesByVersion: Map<string, Series>): Stretch[] {
  const seriesAt = (i: number) => seriesByVersion.get(versions[i]?.version ?? '');
  const stretches: Stretch[] = [];
  let last = null as { series: Series; parts: Part[] } | null;

  for (const part of parts) {
    let series: Series | undefined;
    if (part.release) series = seriesByVersion.get(part.release.version)!;
    else {
      const { a, b } = part.gap;
      const isTheRest = seriesAt(a) === last?.series;
      const isTheStart = seriesAt(a) === seriesAt(b) && seriesAt(b) === seriesAt(b + 1);
      if (isTheRest || isTheStart) series = seriesAt(a);
      else stretches.push({ gap: part.gap });
    }
    if (!series) continue;
    if (last?.series !== series) stretches.push(last = { series, parts: [] });
    last.parts.push(part);
  }
  return stretches;
}


export function ChangelogPage() {
  useTitle(t('nav.patch_notes'));
  const view = useData(loadChangelog);
  const opensOn = useRef<string | null>(versionNamed());   // the address names a version once, as the page opens

  return (
    <>
      <PageHeader title={t('nav.patch_notes')} sub={t('pages.changelog.sub')} />
      <DataView
        view={view}
        className="cl-page"
        skeleton={<><SkeletonBlock height={180} /><SkeletonBlock height={56} /><SkeletonBlock height={56} /></>}
      >
        {(log) => {
          if (!log.versions?.length) return <EmptyState title={t('pages.changelog.empty_title')}>{t('pages.changelog.empty_sub')}</EmptyState>;
          // Another version runs, or there are other notes: the page is drawn afresh.
          const key = [log.current, ...log.versions.map((v) => v.version)].join();
          return <PatchNotes key={key} log={log} opensOn={opensOn} onStale={view.reload} />;
        }}
      </DataView>
    </>
  );
}

interface PatchNotesProps { log: Changelog; opensOn: MutableRefObject<string | null>; onStale: () => void }

/** The whole page's frame comes from the list of versions: its series, their headings, the list beside the notes. The
 *  notes themselves are drawn into it as they are told. */
function PatchNotes({ log, opensOn, onStale }: PatchNotesProps) {
  const { current, versions } = log;
  const newest = versions[0]!.version;
  const series = useMemo(() => seriesOf(versions), [versions]);
  const seriesByVersion = useMemo(() => new Map(series.flatMap((s) => s.releases.map((r) => [r.version, s]))), [series]);

  useEffect(() => markVersionSeen(current), [current]);
  const chunks = useChunks(log, onStale);

  // The version asked for is the one named until the reader scrolls on: the last ones are too short to reach the top.
  const asked = useRef<string | null>(null);
  const [barAt, setBarAt] = useState(newest);
  const reading = useReading(versions, (top) => { if (top && !asked.current) setBarAt(top); });
  const scrollsOn = () => { asked.current = null; };
  useListener(window, 'wheel', scrollsOn, { passive: true });
  useListener(window, 'touchmove', scrollsOn, { passive: true });
  useListener(window, 'keydown', scrollsOn, { passive: true });

  // The address follows, a moment behind: a scroll past ten versions names the one it stops at.
  const { at } = reading;
  useEffect(() => {
    if (at === undefined) return;
    const naming = setTimeout(() => {
      const version = asked.current || at;
      if (version) nameVersion(version === newest ? null : version);
    }, 400);
    return () => clearTimeout(naming);
  }, [at, newest]);

  const open = useRef(true);
  useEffect(() => () => { open.current = false; }, []);
  const going = useRef(0);   // the last version asked for is the one gone to, whichever answer comes first
  async function reach(version: string) {
    const mine = ++going.current;
    const got = await chunks.reach(version);
    if (!got || !open.current || mine !== going.current) return;
    // The newest release of a series sits directly under its own heading, so going to it means going to the series;
    // anything older is scrolled to on its own.
    const isNewest = got.el.dataset.version === seriesByVersion.get(version)!.releases[0]!.version;
    const to = isNewest ? got.el.closest('.cl-series')! : got.el;
    // In one step where the way there is not all drawn: a slide over notes that are not there shows nothing of them.
    const atOnce = stillMotion() || got.fresh || chunks.gapOnTheWayTo(to);
    to.scrollIntoView({ behavior: atOnce ? 'auto' : 'smooth', block: 'start' });
  }
  function jump(version: string) {
    asked.current = version;
    setBarAt(version);
    void reach(version);
  }

  // A link to a version (`/changelog#v2.3.0`), a reload or Back: the page opens on it, once it is on the page.
  useEffect(() => {
    const named = opensOn.current;
    opensOn.current = null;
    if (!named || named === newest || !seriesByVersion.has(named)) return;
    const soon = requestAnimationFrame(() => jump(named));
    return () => cancelAnimationFrame(soon);
  }, []);

  const hold = useCallback((version: string, el: HTMLElement | null) => {
    chunks.holdRelease(version, el);
    reading.hold(version, el);
  }, []);

  return (
    <div className="cl-wrap">
      <Contents series={series} current={current} at={at} onPick={reach} />
      <VersionBar series={series} current={current} value={barAt} onPick={jump} />
      <div className="cl-list">
        {stretchesOf(chunks.parts, versions, seriesByVersion).map((stretch) => (
          stretch.gap
            ? <ChangelogGap key={stretch.gap.key} gap={stretch.gap} chunks={chunks} />
            : <SeriesSection key={stretch.series.key} {...stretch} current={current} chunks={chunks} hold={hold} />
        ))}
      </div>
    </div>
  );
}

/** Which version is being read: the topmost release in the upper part of the window; null when there is none there, and
 *  undefined before the window has been looked at. `onLook` is told at every look. */
function useReading(versions: Version[], onLook: (top: string | null) => void) {
  const [at, setAt] = useState<string | null | undefined>(undefined);
  const look = useRef(onLook);
  look.current = onLook;

  const [{ spy, hold }] = useState(() => {
    const onScreen = new Set<string>();
    const held = new Map<string, HTMLElement>();
    const narrow = matchMedia('(max-width: 1179px)').matches;   // the bar's layout (app.css): read from just under it
    const spy = new IntersectionObserver((entries) => {
      for (const { target, isIntersecting } of entries) {
        const version = (target as HTMLElement).dataset.version!;
        if (isIntersecting) onScreen.add(version); else onScreen.delete(version);
      }
      const top = versions.find((v) => onScreen.has(v.version))?.version ?? null;
      look.current(top);
      setAt(top);
    }, { rootMargin: narrow ? '-120px 0px -60% 0px' : '-12% 0px -72% 0px' });
    const hold = (version: string, el: HTMLElement | null) => {
      const was = held.get(version);
      if (was) spy.unobserve(was);
      if (el) { held.set(version, el); spy.observe(el); } else held.delete(version);
    };
    return { spy, hold };
  });
  useLayoutEffect(() => () => spy.disconnect(), [spy]);
  return { at, hold };
}

// ---------------------------------------------------------------- the ways about

interface ContentsProps {
  series: Series[];
  current: string;
  /** The version being read, marked together with the series it belongs to. */
  at?: string | null;
  onPick: (version: string) => void;
}

/** The list beside the notes: every series, every version, one click to any of them. */
function Contents({ series, current, at, onPick }: ContentsProps) {
  const list = useRef<HTMLElement>(null);
  const row = useRef<HTMLButtonElement>(null);

  // Keeps the marked row in view without ever moving the page: only the list itself scrolls.
  useLayoutEffect(() => {
    const box = list.current!;
    if (!row.current || box.scrollHeight <= box.clientHeight) return;
    const r = row.current.getBoundingClientRect();
    const b = box.getBoundingClientRect();
    if (r.top < b.top + 4) box.scrollTop += r.top - b.top - 4;
    else if (r.bottom > b.bottom - 4) box.scrollTop += r.bottom - b.bottom + 4;
  }, [at]);

  return (
    <nav ref={list} className="cl-toc" aria-label={t('pages.changelog.versions')}>
      <p className="cl-toc-title">{t('pages.changelog.versions')}</p>
      <ul className="cl-toc-list">
        {series.map(({ key, releases }) => (
          <li key={key} className={cn('cl-toc-series', releases.some((r) => r.version === at) && 'is-at')}>
            <button type="button" className="cl-toc-head" onClick={() => onPick(releases[0]!.version)}>
              <span className="cl-toc-key mono">{`v${key}`}</span>
              <span className="cl-toc-n">{releases.length}</span>
            </button>
            <ul className="cl-toc-vers">
              {releases.map(({ version }) => (
                <li key={version}>
                  <button
                    ref={version === at ? row : undefined}
                    type="button"
                    className={cn('cl-toc-ver', 'mono', version === current && 'is-running', version === at && 'is-at')}
                    onClick={() => onPick(version)}
                  >
                    {version}
                  </button>
                </li>
              ))}
            </ul>
          </li>
        ))}
      </ul>
    </nav>
  );
}

interface VersionBarProps { series: Series[]; current: string; value: string; onPick: (version: string) => void }

/** Where the list does not fit beside the notes: FinUI's jump bar, which stays at the top. */
function VersionBar({ series, current, value, onPick }: VersionBarProps) {
  const bar = useRef<HTMLDivElement>(null);
  // It has a ground of its own only while notes pass under it: the page's is not one flat colour.
  const [stuck, setStuck] = useState(false);
  useListener(window, 'scroll', () => {
    const el = bar.current;
    if (!el) return;   // the page under it just went: listeners are let go a moment after what they listen for
    setStuck(el.getBoundingClientRect().top <= parseFloat(getComputedStyle(el).top) + 1);
  }, { passive: true });

  const groups = useMemo(() => series.map((s) => ({
    title: <span><NoteText>{s.headline}</NoteText></span>,
    items: s.releases.map((r) => ({
      key: r.version,
      label: 'v' + r.version,
      note: r.date ? longDate(r.date) : '',
      mark: r.version === current ? t('pages.changelog.running') : undefined,
    })),
  })), [series, current]);

  return (
    <div ref={bar} className={cn('cl-bar', stuck && 'is-stuck')}>
      <JumpBar
        label={t('pages.changelog.versions')}
        newer={t('pages.changelog.newer')}
        older={t('pages.changelog.older')}
        groups={groups}
        value={value}
        onChange={onPick}
      />
    </div>
  );
}

// ---------------------------------------------------------------- the notes

type Hold = (version: string, el: HTMLElement | null) => void;
interface SeriesSectionProps { series: Series; parts: Part[]; current: string; chunks: Chunks; hold: Hold }

/** A series' heading over its releases, from the list of versions alone: it says how many there are and what they were
 *  about whichever of them are drawn. Nothing folds: every series stands open and the list of versions is how you get
 *  about. A page that hides most of itself behind a click is worse than a long one you can jump around. */
function SeriesSection({ series: { key, releases, about, headline }, parts, current, chunks, hold }: SeriesSectionProps) {
  const newest = releases[0]!;
  const oldest = releases.at(-1)!;
  const made = days(oldest.started || oldest.date, newest.date);

  return (
    <section className={cn('cl-series', releases.some((r) => r.version === current) && 'is-current')} data-key={key}>
      <div className="cl-series-head">
        <span className="cl-series-name mono">{`v${key}`}</span>
        <span className="cl-series-range mono">
          {releases.length > 1 ? `${oldest.version} – ${newest.version}` : newest.version}
        </span>
        {headline && <span className="cl-series-about"><NoteText>{headline}</NoteText></span>}
        <span className="cl-series-meta">
          {t('pages.changelog.releases', { count: releases.length })}
          {made && ` · ${made}`}
        </span>
      </div>
      <div className="cl-series-body">
        {parts.map((part) => (
          part.gap
            ? <ChangelogGap key={part.gap.key} gap={part.gap} chunks={chunks} />
            : <ReleaseNotes key={part.release.version} release={part.release} running={part.release.version === current} about={about} hold={hold} />
        ))}
      </div>
    </section>
  );
}

interface ReleaseNotesProps { release: Release; running: boolean; about: string; hold: Hold }

const ReleaseNotes = memo(function ReleaseNotes({ release, running, about, hold }: ReleaseNotesProps) {
  const { version, date, started } = release;
  const ref = useCallback((el: HTMLElement | null) => hold(version, el), [version, hold]);
  // The series' heading already says what its x.y.0 is called; said twice it reads as a stutter.
  const summary = release.summary?.trim() === about ? null : release.summary;

  return (
    <article ref={ref} className={cn('cl-release', running && 'is-current')} aria-labelledby={`cl-${version}`} data-version={version}>
      <header className="cl-head">
        <h2 className="cl-version mono" id={`cl-${version}`}>{'v' + version}</h2>
        {running && <Chip className="cl-running"><Icon name="check" size={12} />{t('pages.changelog.running')}</Chip>}
        {date && <time className="cl-date" dateTime={date}>{days(started || date, date)}</time>}
      </header>
      {summary && <p className="cl-summary"><NoteText>{summary}</NoteText></p>}
      {/* On a phone the series has no heading of its own: its x.y.0 carries the title. */}
      {!summary && release.summary && about && (
        <p className="cl-summary cl-about" aria-hidden="true"><NoteText>{about}</NoteText></p>
      )}
      {release.groups?.filter((g) => g.items?.length).map((g) => <NotesOfKind key={g.kind} {...g} />)}
    </article>
  );
});

const KINDS: Record<string, { icon: IconName; className: string }> = {
  Added: { icon: 'plus', className: 'cl-added' },
  Changed: { icon: 'sliders', className: 'cl-changed' },
  Security: { icon: 'shield', className: 'cl-security' },
  Performance: { icon: 'gauge', className: 'cl-performance' },
  Stability: { icon: 'anchor', className: 'cl-stability' },
  Fixed: { icon: 'check', className: 'cl-fixed' },
  Removed: { icon: 'x', className: 'cl-removed' },
};

/** Every note is a row of its own with its kind named before it, as Zen's release notes do it: no bullets, one column of
 *  kinds down the left, so a reader looking for what was fixed reads straight down it. The heading names the group for
 *  a screen reader (each row's own name is hidden from it, or every line would say "Added" again), and on a phone,
 *  which has no room for the column, it is what is read. */
function NotesOfKind({ kind, items }: Release['groups'][number]) {
  const { icon, className } = KINDS[kind] ?? KINDS.Changed!;
  return (
    <section className="cl-group">
      <h3 className={cn('cl-kind', className)}><Icon name={icon} size={14} />{kindName(kind)}</h3>
      <ul className="cl-items">
        {items.map((note, i) => (
          <li key={i}>
            <span className={cn('cl-tag', className)} aria-hidden="true"><Icon name={icon} size={14} /><span>{kindName(kind)}</span></span>
            <span className="cl-text"><Note>{note}</Note></span>
          </li>
        ))}
      </ul>
    </section>
  );
}

/** A note that opens on a bold name and a colon: on a phone the name is a line of its own and the colon goes (app.css). */
function Note({ children }: { children: string }) {
  const [, name, colon, rest] = /^(\*\*.+?\*\*)(\s?[:：]\s*)(.+)$/s.exec(children) ?? [];
  if (!name) return <NoteText>{children}</NoteText>;
  return (
    <>
      <span className="cl-lead"><NoteText>{name}</NoteText><span className="cl-colon">{colon}</span></span>
      <span className="cl-rest"><NoteText>{rest!}</NoteText></span>
    </>
  );
}
