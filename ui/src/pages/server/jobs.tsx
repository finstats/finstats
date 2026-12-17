// Server → Jobs: Jellyfin's own jobs, live. Its scheduled tasks say what the code is called ("Detect and Analyze Media
// Segments"); this says what they are doing to the server, how far along they are and how much is left. The list is a
// request of its own, because it is worth nothing if it is a quarter of an hour old.

import { Children, type ReactNode, useEffect, useState } from 'react';
import { RelTime } from '@/components/time';
import { Badge } from '@/components/ui/badge';
import { Card } from '@/components/ui/card';
import { Chip } from '@/components/ui/chip';
import { PlainTable } from '@/components/ui/data-table';
import { InlineError } from '@/components/ui/field';
import { Icon } from '@/components/ui/icon';
import { Meter } from '@/components/ui/meter';
import { SkeletonCard, SkeletonRows } from '@/components/ui/skeleton';
import { cn } from '@/finui/cn';
import type { IconName } from '@/finui/icons';
import { type ApiError, api, isAbort } from '@/lib/api';
import { DataView } from '@/lib/data';
import { duration, untilText } from '@/lib/format';
import { useEvery, useSignal } from '@/lib/hooks';
import { t, tNode } from '@/lib/i18n';
import type { Stamp } from '@/lib/types';
import type { SectionProps } from '@/pages/server';

interface Job {
  id: string;
  name: string;
  /** What it is for, in FinStats' words. */
  what: string;
  running: boolean;
  state?: string | null;
  /** Jellyfin does not list it among its own. */
  hidden?: boolean;
  /** In percent. */
  progress?: number | null;
  /** Seconds left; nothing until FinStats has watched the percentage move. */
  eta_s?: number | null;
  watching_since?: Stamp | null;
  /** How long the percentage has stood still. */
  unchanged_for_s?: number | null;
  last_duration_s?: number | null;
  last_result?: string | null;
  last_run_at?: Stamp | null;
  next_at?: Stamp | null;
  /** When it runs, in words. */
  schedule?: string[] | null;
}

/** `/api/jellyfin/jobs`. */
interface JobList {
  jobs?: Job[];
  /** How many of them run now. */
  running: number;
  /** Jellyfin did not answer just now: this is its last answer. */
  error?: string | null;
}

interface Jobs {
  list: JobList | null;
  /** What went wrong when FinStats was last asked. */
  error: string;
  /** Ticks, for what says how long something has lasted. */
  now: number;
}

// A percentage that only moves every quarter of an hour is not a progress bar; with nothing running there is none to move.
const WHILE_RUNNING_MS = 3000;
const AT_REST_MS = 20_000;

function useJobs(): Jobs {
  const signal = useSignal();
  const [list, setList] = useState<JobList | null>(null);
  const [error, setError] = useState('');
  const [askedAt, setAskedAt] = useState(0);
  const [now, setNow] = useState(Date.now);

  async function load() {
    try {
      setList(await api.get('/jellyfin/jobs', null, { signal }));
      setError('');
    } catch (e) {
      const { status, message } = e as ApiError;
      if (isAbort(e) || status === 401) return;
      setError(message);
    }
    setAskedAt(Date.now());
    setNow(Date.now());
  }

  useEffect(() => { void load(); }, []);
  useEvery(() => {
    if (list?.running || Date.now() - askedAt >= AT_REST_MS) return load();
    setNow(Date.now());
  }, WHILE_RUNNING_MS, { visibleOnly: true });

  return { list, error, now };
}

export function JobsSection({ server }: SectionProps) {
  const jobs = useJobs();
  const running = jobs.list?.running ?? 0;

  return (
    <DataView view={server} className="fui-sections__body stack" skeleton={<SkeletonCard rows={3} />}>
      {() => (
        <Card
          id="jobs"
          title={t('pages.server.jobs.title')}
          sub={t('pages.server.jobs.sub')}
          actions={<Badge live hidden={!running}><span>{t('pages.server.jobs.running_count', { count: running })}</span></Badge>}
        >
          <div className="net-stack">
            <JobsBody {...jobs} />
          </div>
        </Card>
      )}
    </DataView>
  );
}

function JobsBody({ list, error, now }: Jobs) {
  if (!list) return error ? <InlineError id="jobs-err">{error}</InlineError> : <SkeletonRows count={3} />;

  const jobs = list.jobs ?? [];
  const running = jobs.filter((job) => job.running);
  return (
    <>
      {list.error && <p className="fui-field__help">{t('pages.server.jobs.stale', { error: list.error })}</p>}
      {running.length
        ? <div className="job-list">{running.map((job) => <RunningJob key={job.id} job={job} now={now} />)}</div>
        : <p className="fui-field__help">{t('pages.server.jobs.nothing_running')}</p>}
      <IdleJobs jobs={jobs.filter((job) => !job.running)} />
    </>
  );
}

// ---------------------------------------------------------------- under way

/** Shorter than this, a percentage that stands still is only a slow one. */
const STILL_S = 30;

function RunningJob({ job, now }: { job: Job; now: number }) {
  const pct = Math.round(job.progress || 0);
  return (
    <div className="job">
      <div className="job-head">
        <strong>{job.name}</strong>
        <Badge live>{job.state === 'Cancelling' ? t('pages.server.jobs.stopping') : t('pages.server.jobs.running')}</Badge>
        <span className="job-pct mono">{t('pages.server.jobs.percent', { pct })}</span>
      </div>
      <Meter
        wide
        label={t('pages.server.jobs.progress_aria', { name: job.name })}
        value={Math.max(pct, 1) / 100}   // a sliver, however early it is
        aria-valuenow={pct}
      />
      <div className="job-meta">
        <TimeLeft seconds={job.eta_s} />
        <StoodStill job={job} />
        <Watched job={job} now={now} />
        {!!job.last_duration_s && (
          <span className="muted">{t('pages.server.jobs.last_took', { time: duration(job.last_duration_s) })}</span>
        )}
      </div>
      <p className="fui-field__help job-what">{job.what}</p>
    </div>
  );
}

/** "about 4 minutes left" when FinStats has watched the percentage move and, when it has not, the same sentence with
 *  three cycling dots where the time will go. A guess put there would read exactly like an estimate, so there is none. */
function TimeLeft({ seconds }: { seconds: number | null | undefined }) {
  if (seconds == null) return <NoEstimate />;
  if (seconds <= 5) return <span>{t('pages.server.jobs.finishing')}</span>;
  return <span>{tNode('pages.server.jobs.eta', { time: <strong>{duration(seconds)}</strong> })}</span>;
}

/** "about ... left": the words around the dots make them mean something. Alone they read as a page still loading. */
function NoEstimate() {
  const dots = <span className="dots" aria-hidden="true"><span>.</span><span>.</span><span>.</span></span>;
  const word = (part: ReactNode) => {
    if (typeof part !== 'string') return part;
    return part.trim() && <span aria-hidden="true">{part.trim()}</span>;
  };
  return (
    <span className="job-working">
      {Children.map(tNode('pages.server.jobs.eta_dots', { dots }), word)}
      <span className="sr-only">{t('pages.server.jobs.eta_none')}</span>
    </span>
  );
}

/** A percentage that has not moved for a while: a slow job, said out loud, so it does not read as a stuck page. Jellyfin
 *  only reports progress when the job bothers to, and some barely do. */
function StoodStill({ job }: { job: Job }) {
  if (!job.unchanged_for_s || job.unchanged_for_s < STILL_S) return null;
  const time = duration(job.unchanged_for_s);
  return <span className="muted">{t('pages.server.jobs.still', { pct: Math.round(job.progress || 0), time })}</span>;
}

/** How long FinStats has been watching, which is how young the estimate is. Left out when the job has stood still for
 *  that whole time, because then the line above has already said it. */
function Watched({ job, now }: { job: Job; now: number }) {
  if (!job.watching_since) return null;
  const watched = Math.max(1, Math.floor(now / 1000) - job.watching_since);
  const still = job.unchanged_for_s ?? 0;
  if (still >= STILL_S && watched - still <= 5) return null;
  return <span className="muted">{t('pages.server.jobs.watched_for', { time: duration(watched) })}</span>;
}

// ---------------------------------------------------------------- at rest

function IdleJobs({ jobs }: { jobs: Job[] }) {
  return (
    <PlainTable
      className="jobs-table"
      rows={jobs}
      rowKey={(job) => job.id}
      empty={null}
      columns={[
        {
          key: 'job',
          header: t('pages.server.jobs.job'),
          cell: (job) => (
            <div className="job-cell">
              <span>
                {job.name}
                {job.hidden && <Chip>{t('pages.server.jobs.hidden')}</Chip>}
              </span>
              <span className="cell-sub job-what">{job.what}</span>
            </div>
          ),
        },
        {
          key: 'runs',
          header: t('pages.server.jobs.runs'),
          cell: (job) => (
            <div className="job-cell">
              <span>{job.schedule?.length ? job.schedule.join(', ') : t('pages.server.jobs.on_demand')}</span>
              {!!job.next_at && <span className="cell-sub">{t('pages.server.jobs.next', { when: untilText(job.next_at) })}</span>}
            </div>
          ),
        },
        { key: 'last', header: t('pages.server.jobs.last_run'), cell: (job) => <LastRun job={job} /> },
      ]}
    />
  );
}

const RESULTS: Record<string, { className: string; icon: IconName; label: string }> = {
  Completed: { className: 'sev-good', icon: 'check', label: t('pages.server.result.Completed') },
  Failed: { className: 'sev-critical', icon: 'alert', label: t('pages.server.result.Failed') },
  Aborted: { className: 'sev-warning', icon: 'alert', label: t('pages.server.result.Aborted') },
  Cancelled: { className: 'sev-warning', icon: 'alert', label: t('pages.server.result.Cancelled') },
};

function LastRun({ job: { last_run_at: at, last_result: how, last_duration_s: took } }: { job: Job }) {
  // A result FinStats does not know is said in Jellyfin's own word.
  const result = how ? RESULTS[how] ?? { className: 'sev-info', icon: 'info' as const, label: how } : null;
  return (
    <div className="job-cell">
      {at ? <RelTime at={at} /> : <span className="muted">{t('pages.server.jobs.never_run')}</span>}
      {result && (
        <span className="cell-sub">
          <span className={cn('fui-badge--status', result.className)}>
            <Icon name={result.icon} size={12} />
            {result.label}
            {took != null && ` · ${duration(took)}`}
          </span>
        </span>
      )}
    </div>
  );
}
