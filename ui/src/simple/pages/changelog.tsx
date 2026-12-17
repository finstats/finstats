// Simple mode's Patch notes: every release since the first, newest first, as plainly as a changelog reads. Each release
// is its version and day (the running one says so), its line of what it is about when it has one, and each kind of
// change named once over a list of its notes. A list of versions in the head jumps to any of them; nothing is folded.
// They are drawn a chunk at a time (lib/changelog-chunks): the newest few at once, the rest as the reader gets to it.

import { memo, type RefObject, useCallback, useEffect, useRef } from 'react';
import { EmptyState } from '@/components/ui/empty';
import { Icon } from '@/components/ui/icon';
import { SkeletonLine } from '@/components/ui/skeleton';
import { ChangelogGap } from '@/components/changelog-gap';
import {
  type Changelog, type Chunks, loadChangelog, nameVersion, type Release, useChunks, versionNamed,
} from '@/lib/changelog-chunks';
import { days, kindName, NoteText } from '@/lib/changelog-text';
import { DataView, useData } from '@/lib/data';
import { useTitle } from '@/lib/hooks';
import { t } from '@/lib/i18n';
import { markVersionSeen } from '@/lib/state';

/** How the list of versions, in the page's head, reaches the notes under it. */
type Go = (version: string) => void;

export function ChangelogPage() {
  useTitle(t('nav.patch_notes'));
  const view = useData(loadChangelog);
  const go = useRef<Go>(() => {});
  const opensOn = useRef(versionNamed());   // the address names a version once, as the page opens
  return (
    <div id="simple-changelog" className="simple-changelog">
      <div className="simple-panel-head">
        <h1 className="simple-page-title"><Icon name="tag" size={22} />{t('nav.patch_notes')}</h1>
        <div className="simple-head__tools"><VersionList log={view.data} onPick={(version) => go.current(version)} /></div>
      </div>
      <DataView view={view} className="simple-panel simple-changelog__body" skeleton={<ReleaseWaiting />}>
        {(log) => {
          if (!log?.versions?.length) {
            return <EmptyState title={t('simple.changelog.empty_title')}>{t('simple.changelog.empty_sub')}</EmptyState>;
          }
          // Another version runs, or there are other notes: the page is drawn afresh.
          const key = [log.current, ...log.versions.map((v) => v.version)].join();
          return <Releases key={key} log={log} go={go} opensOn={opensOn} onStale={view.reload} />;
        }}
      </DataView>
    </div>
  );
}

/** Every version there is, to jump to one. It is a way there rather than a choice, so it never keeps what was picked. */
function VersionList({ log, onPick }: { log: Changelog | undefined; onPick: Go }) {
  return (
    <select
      className="simple-select"
      id="simple-changelog-jump"
      aria-label={t('simple.changelog.jump')}
      value=""
      onChange={({ currentTarget: list }) => {
        if (list.value) onPick(list.value);
        list.value = '';
      }}
    >
      <option value="">{t('simple.changelog.jump')}</option>
      {log?.versions?.map(({ version }) => (
        <option key={version} value={version}>
          {version === log.current ? t('simple.changelog.running_option', { version }) : version}
        </option>
      ))}
    </select>
  );
}

interface ReleasesProps {
  log: Changelog;
  /** Where the way to a version is left for the list in the head. */
  go: RefObject<Go>;
  opensOn: RefObject<string>;
  onStale: () => void;
}

function Releases({ log, go, opensOn, onStale }: ReleasesProps) {
  const { current, versions } = log;
  const newest = versions[0]!.version;
  const chunks = useChunks(log, onStale);
  useEffect(() => markVersionSeen(current), [current]);

  const going = useRef(0);   // the last version asked for is the one gone to, whichever answer comes first
  async function goTo(version: string) {
    const mine = ++going.current;
    const reached = await chunks.reach(version);
    if (!reached || mine !== going.current) return;
    reached.el.scrollIntoView({ block: 'start' });
    reached.el.querySelector('h2')?.focus({ preventScroll: true });
    nameVersion(version === newest ? null : version);
  }

  useEffect(() => {
    go.current = goTo;
    // A link to a version (`/changelog#v2.3.0`), a reload or Back: the page opens on it, once it is on the page.
    const named = opensOn.current;
    opensOn.current = '';
    const known = named !== newest && versions.some((v) => v.version === named);
    const soon = known ? requestAnimationFrame(() => goTo(named)) : 0;
    return () => {
      going.current = -1;
      cancelAnimationFrame(soon);
    };
  }, []);

  return (
    <div className="simple-changelog__list">
      {chunks.parts.map(({ release, gap }) => {
        if (gap) return <ChangelogGap key={gap.key} gap={gap} chunks={chunks} />;
        const { version } = release;
        return <ReleaseNotes key={version} release={release} isRunning={version === current} hold={chunks.holdRelease} />;
      })}
    </div>
  );
}

interface ReleaseNotesProps {
  release: Release;
  isRunning: boolean;
  hold: Chunks['holdRelease'];
}

const ReleaseNotes = memo(function ReleaseNotes({ release, isRunning, hold }: ReleaseNotesProps) {
  const { version, date, started, summary, groups } = release;
  const ref = useCallback((el: HTMLElement | null) => hold(version, el), [version]);
  return (
    <section ref={ref} className="simple-release" id={`v${version}`}>
      <h2 className="simple-release__head" tabIndex={-1}>
        <span className="simple-release__version">{version}</span>
        {date && <time className="simple-release__day" dateTime={date}>{days(started || date, date)}</time>}
        {isRunning && <span className="simple-release__now"><Icon name="check" size={12} />{t('simple.changelog.running')}</span>}
      </h2>
      {summary && <p className="simple-release__title"><NoteText>{summary}</NoteText></p>}
      {groups.filter(({ items }) => items.length).map(({ kind, items }) => <Notes key={kind} kind={kind} notes={items} />)}
    </section>
  );
});

function Notes({ kind, notes }: { kind: string; notes: string[] }) {
  return (
    <>
      <h3 className="simple-release__kind">{kindName(kind)}</h3>
      <ul className="simple-release__notes">
        {notes.map((note, i) => <li key={i}><NoteText>{note}</NoteText></li>)}
      </ul>
    </>
  );
}

/** A release before it is known. How long it will be nobody can say: it is the last thing on the page. */
function ReleaseWaiting() {
  return (
    <div className="simple-release">
      <h2 className="simple-release__head"><SkeletonLine width={220} height={14} /></h2>
      <p className="simple-release__title"><SkeletonLine width="70%" height={9} /></p>
      <h3 className="simple-release__kind"><SkeletonLine width={80} height={8} /></h3>
      <ul className="simple-release__notes">
        {['90%', '75%', '85%', '60%'].map((width) => <li key={width}><SkeletonLine width={width} height={8} /></li>)}
      </ul>
    </div>
  );
}
