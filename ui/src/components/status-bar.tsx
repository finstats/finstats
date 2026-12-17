// The line along the edge of the window: what is playing, how many plays there are, when the library was read, and the
// version. Pushed when it changes; asked for every 10 s (while the tab is on screen) only while the live channel is not there.

import { useEffect, useRef, useState } from 'react';
import { notePlaying } from '@/components/now-playing';
import { Icon } from '@/components/ui/icon';
import { cn } from '@/finui/cn';
import { api, type ApiError, isAbort } from '@/lib/api';
import { dateTime, relTime } from '@/lib/format';
import { useEvery, useFollow, useSignal } from '@/lib/hooks';
import { t } from '@/lib/i18n';
import { noteRunningVersion, running } from '@/lib/state';
import { useShared } from '@/lib/store';

/** `/api/summary`. */
interface Summary {
  collector_ok?: boolean;
  /** Jellyfin pushes what is playing, rather than being asked. */
  collector_live?: boolean;
  active_sessions?: number;
  plays_total?: number;
  last_sync_at?: number | null;
  version?: string;
}

const ASK_MS = 10_000;
const AGE_MS = 30_000;

function useSummary(): { summary: Summary | null; unreachable: boolean } {
  const [summary, setSummary] = useState<Summary | null>(null);
  const [unreachable, setUnreachable] = useState(false);
  const signal = useSignal();
  const answers = useRef(0);

  function take(answer: Summary) {
    answers.current += 1;
    setSummary({ ...answer });
    setUnreachable(false);
    noteRunningVersion(answer.version);
    notePlaying(answer.active_sessions || 0);
  }
  async function ask() {
    const before = answers.current;
    try {
      const answer = await api.get('/summary', null, { signal });
      if (before === answers.current) take(answer);   // one pushed since it was asked for is newer
    } catch (e) {
      if (!isAbort(e) && (e as ApiError).status !== 401) setUnreachable(true);
    }
  }
  useEffect(() => { void ask(); }, []);
  useFollow('summary', { poll: ask, every: ASK_MS, onData: take });
  // "synced 3 min ago" ages by itself: said again from what is already here, without asking.
  useEvery(() => setSummary((was) => was && { ...was }), AGE_MS, { visibleOnly: true });
  return { summary, unreachable };
}

function streamWords(summary: Summary | null, unreachable: boolean): { text: string; title?: string } {
  if (unreachable) return { text: t('statusbar.unreachable') };
  if (!summary) return { text: t('statusbar.connecting') };
  if (!summary.collector_ok) return { text: t('statusbar.collector_offline'), title: t('statusbar.offline_title') };
  return {
    text: t('statusbar.streaming', { count: summary.active_sessions || 0 }),
    title: summary.collector_live ? t('statusbar.pushing_title') : t('statusbar.go_now_playing'),
  };
}

const Separator = () => <span className="sb-sep" aria-hidden="true">·</span>;

export function StatusBar() {
  const { summary, unreachable } = useSummary();
  const version = useShared(running);
  const stream = streamWords(summary, unreachable);
  const isDown = unreachable || !!(summary && !summary.collector_ok);
  const readAt = summary?.last_sync_at;

  return (
    <footer className="statusbar" role="status" aria-label={t('statusbar.label')}>
      <a href="/" className="sb-item sb-link" title={stream.title}>
        <span className={cn('sb-dot', isDown && 'bad', !isDown && summary && 'ok')} />
        <span>{stream.text}</span>
      </a>
      <Separator />
      <span className="sb-item">{summary && t('statusbar.plays', { count: summary.plays_total || 0 })}</span>
      <Separator />
      <span className="sb-item sb-sync" title={readAt ? t('statusbar.last_sync', { when: dateTime(readAt) }) : undefined}>
        {summary && (readAt ? t('statusbar.synced', { when: relTime(readAt) }) : t('statusbar.not_synced'))}
      </span>
      <a
        className="sb-item sb-right sb-link"
        href="https://github.com/finstats/finstats"
        target="_blank"
        rel="noopener noreferrer"
        title={t('statusbar.repo_title')}
      >
        <Icon name="github" size={12} />
        {t('statusbar.repo')}
      </a>
      <Separator />
      <a className="sb-item sb-link" href="/changelog" title={t('nav.patch_notes')} hidden={!version}>
        <span>{version && `v${version}`}</span>
      </a>
    </footer>
  );
}
