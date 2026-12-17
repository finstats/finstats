// What is arriving right now, as Sonarr and Radarr report it. Shared by the Pipeline tab and the dashboard.
//
// The list is polled while a page shows it; the server keeps its snapshot fresh only for as long as somebody is
// actually looking (`?live=1`), so a forgotten tab or the prefetcher never keeps those services busy.

import { Status, type StatusProps } from '@/components/ui/badge';
import { Icon } from '@/components/ui/icon';
import { type ArrPoster, UpcomingPoster } from '@/components/upcoming';
import { api } from '@/lib/api';
import { bytes, duration, pct, relTime } from '@/lib/format';
import { t } from '@/lib/i18n';

export interface Download {
  key: string;
  title: string;
  sub?: string | null;
  state: string;
  /** From 0 to 1. */
  progress?: number | null;
  size?: number | null;
  down_bps?: number | null;
  eta_s?: number | null;
  client?: string | null;
  service_name?: string | null;
  error?: string | null;
  release?: string | null;
  item_id?: string | null;
  poster?: ArrPoster | null;
  requested_by?: { user_id?: string | null; user_name: string } | null;
}

/** `/api/downloads`. */
export interface Downloads {
  at?: number | null;
  rows?: Download[];
  totals?: { down_bps?: number; downloading?: number; queued?: number; importing?: number; failed?: number };
  problems?: { service: string; error: string }[];
  [more: string]: any;
}

export const loadDownloads = (signal?: AbortSignal, live = true): Promise<Downloads> =>
  api.get('/downloads', live ? { live: 1 } : null, { signal });

const STATE: Record<string, Pick<StatusProps, 'tone' | 'icon'> & { label: string }> = {
  downloading: { tone: 'info', icon: 'download', label: t('downloads.state.downloading') },
  importing: { tone: 'info', icon: 'inbox', label: t('downloads.state.importing') },
  stalled: { tone: 'warning', icon: 'alert', label: t('downloads.state.stalled') },
  queued: { tone: 'info', icon: 'clock', label: t('downloads.state.queued') },
  paused: { tone: 'info', icon: 'pause', label: t('downloads.state.paused') },
  checking: { tone: 'info', icon: 'refresh', label: t('downloads.state.checking') },
  failed: { tone: 'critical', icon: 'alert', label: t('downloads.state.failed') },
};
const UNKNOWN = { tone: 'info', icon: 'info', label: t('common.unknown') } as const;
const stateOf = (key: string) => STATE[key] ?? UNKNOWN;

export const stateLabel = (key: string): string => stateOf(key).label;
export const speed = (bps: number | null | undefined): string => (bps && bps > 0 ? `${bytes(bps)}/s` : '–');
export const nothingDownloading = (downloads: Downloads): boolean => !downloads.rows?.length;

/** The bar every download's progress is shown with. */
export function ProgressBar({ fraction, label }: { fraction: number | null | undefined; label?: string }) {
  const done = fraction || 0;
  return (
    <span
      className="dl-bar"
      role="progressbar"
      aria-valuenow={Math.round(done * 100)}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-label={label || t('downloads.done', { pct: pct(done) })}
    >
      <span className="dl-fill" style={{ width: `${Math.max(0, Math.min(1, done)) * 100}%` }} />
    </span>
  );
}

interface DownloadsListProps {
  downloads: Downloads;
  /** Without the row of totals. */
  compact?: boolean;
  /** The most rows to draw; 0 is all of them. */
  limit?: number;
}

/** The whole list, with its totals and what its services could not be asked. */
export function DownloadsList({ downloads, compact, limit = 0 }: DownloadsListProps) {
  const rows = (downloads.rows || []).slice(0, limit || undefined);
  return (
    <>
      {!compact && <Totals downloads={downloads} />}
      {downloads.problems?.map((p) => <Problem key={p.service}>{`${p.service}: ${p.error}`}</Problem>)}
      {rows.length > 0 && (
        <ul className="dl-list">
          {rows.map((download) => <DownloadRow key={download.key} download={download} />)}
        </ul>
      )}
    </>
  );
}

function Totals({ downloads: { totals = {}, at } }: { downloads: Downloads }) {
  return (
    <div className="dl-totals">
      <span className="mono dl-down" title={t('downloads.speed_title')}>
        <Icon name="download" size={13} />
        {speed(totals.down_bps)}
      </span>
      <span>{t('downloads.totals.downloading', { count: totals.downloading || 0 })}</span>
      {!!totals.queued && <span>{t('downloads.totals.queued', { count: totals.queued })}</span>}
      {!!totals.importing && <span>{t('downloads.totals.importing', { count: totals.importing })}</span>}
      {!!totals.failed && <Status tone="critical">{t('downloads.totals.failed', { count: totals.failed })}</Status>}
      {!!at && <span className="muted dl-when">{t('downloads.updated', { when: relTime(at) })}</span>}
    </div>
  );
}

function Problem({ children }: { children: string }) {
  return <p className="dl-error"><Icon name="alert" size={13} />{children}</p>;
}

function DownloadRow({ download: d }: { download: Download }) {
  const { tone, icon, label } = stateOf(d.state);
  const who = d.requested_by;

  return (
    <li className="dl-row">
      <UpcomingPoster entry={{ title: d.title, poster: d.poster }} width={96} size="sm" />
      <div className="dl-main">
        <div className="dl-line">
          {d.item_id
            ? <a className="dl-title" href={`/items/${d.item_id}`}>{d.title}</a>
            : <span className="dl-title">{d.title}</span>}
          {d.sub && <span className="muted">{` · ${d.sub}`}</span>}
        </div>
        <div className="dl-meta">
          <Status tone={tone} icon={icon}>{label}</Status>
          {!!d.size && (
            <span className="mono">
              {t('downloads.of', { done: bytes(d.size * (d.progress || 0)), size: bytes(d.size) })}
            </span>
          )}
          {!!d.down_bps && d.down_bps > 0 && (
            <span className="mono dl-down"><Icon name="download" size={12} />{speed(d.down_bps)}</span>
          )}
          {!!d.eta_s && <span className="mono">{t('downloads.left', { time: duration(d.eta_s) })}</span>}
          {d.client && (
            <span className="muted" title={t('downloads.handed', { service: d.service_name || 'Sonarr', client: d.client })}>
              {d.client}
            </span>
          )}
          {who && (
            <span className="dl-who">
              <Icon name="inbox" size={12} />
              {who.user_id ? <a href={`/users/${who.user_id}`}>{who.user_name}</a> : who.user_name}
            </span>
          )}
        </div>
        {d.error && <Problem>{d.error}</Problem>}
        <ProgressBar fraction={d.progress} />
        {d.release && d.release !== d.title && <div className="dl-release mono" title={d.release}>{d.release}</div>}
      </div>
    </li>
  );
}
