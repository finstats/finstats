// What Jellyfin says of itself: read by FinStats every so often, and shared by the sections about it.

import { type ReactNode, useState } from 'react';
import { Button } from '@/components/ui/button';
import { EmptyState } from '@/components/ui/empty';
import { InlineError } from '@/components/ui/field';
import { Icon } from '@/components/ui/icon';
import { type ApiError, api, isAbort } from '@/lib/api';
import { DataView, type View } from '@/lib/data';
import { useEvery, useSignal } from '@/lib/hooks';
import { t } from '@/lib/i18n';
import type { Stamp } from '@/lib/types';

export interface SystemInfo {
  server_name?: string | null;
  version?: string | null;
  operating_system?: string | null;
  architecture?: string | null;
  encoder_location?: string | null;
  transcoding_temp_path?: string | null;
  cache_path?: string | null;
  program_data_path?: string | null;
  log_path?: string | null;
  has_update_available?: boolean;
  has_pending_restart?: boolean;
}
export interface Volume {
  /** Jellyfin's own folders are named by FinStats, in English; a library's folder by the library. */
  label?: string | null;
  kind?: 'library' | 'system' | null;
  path?: string | null;
  used_bytes: number;
  free_bytes: number;
}
export interface Device {
  device_id?: string | null;
  name?: string | null;
  app?: string | null;
  app_version?: string | null;
  last_user_id?: string | null;
  last_user_name?: string | null;
  last_seen?: Stamp | null;
}
export interface Plugin { name?: string | null; version?: string | null; status?: string | null; description?: string | null }

/** `/api/server`. */
export interface ServerDetails {
  /** Nothing before Jellyfin has been asked for the first time. */
  fetched_at?: Stamp | null;
  info?: SystemInfo | null;
  storage?: (Volume | null)[] | null;
  devices?: Device[] | null;
  plugins?: Plugin[] | null;
}

export const loadServer = (signal?: AbortSignal): Promise<ServerDetails> => api.get('/server', null, { signal });

interface ServerViewProps {
  server: View<ServerDetails>;
  skeleton: ReactNode;
  children: (details: ServerDetails) => ReactNode;
}

/** A section drawn from the details, or the offer to fetch them when nobody has yet. */
export function ServerView({ server, skeleton, children }: ServerViewProps) {
  return (
    <DataView view={server} className="fui-sections__body stack" skeleton={skeleton}>
      {(details) => (details.fetched_at ? children(details) : <FetchPrompt onFetched={server.show} />)}
    </DataView>
  );
}

const LOOK_AGAIN_MS = 2000;
const GIVE_UP_MS = 30_000;

/** Asks Jellyfin now, and waits until its answer has been kept. */
function FetchPrompt({ onFetched }: { onFetched: (details: ServerDetails) => void }) {
  const signal = useSignal();
  const [asking, setAsking] = useState(false);
  const [giveUpAt, setGiveUpAt] = useState<number | null>(null);
  const [error, setError] = useState('');

  function failed(message: string) {
    setAsking(false);
    setGiveUpAt(null);
    setError(message);
  }

  async function ask() {
    setError('');
    setAsking(true);
    try {
      await api.post('/tasks/sync_server/run', {}, { signal });
    } catch (e) {
      const { status, message } = e as ApiError;
      if (isAbort(e) || status === 401) return;
      // 409: it is being fetched already, and is waited for just the same.
      if (status !== 409) return failed(message);
    }
    setGiveUpAt(Date.now() + GIVE_UP_MS);
  }

  useEvery(async () => {
    const details = await loadServer(signal).catch(() => null);
    if (details?.fetched_at) onFetched(details);
    else if (giveUpAt && Date.now() > giveUpAt) failed(t('pages.server.fetch.timeout'));
  }, giveUpAt && LOOK_AGAIN_MS);

  const way = (
    <div className="fui-empty__action">
      <Button variant="primary" busy={asking && t('pages.server.fetch.busy')} onClick={ask}>
        <Icon name="refresh" size={14} />
        {t('pages.server.fetch.button')}
      </Button>
      <div>{error && <InlineError id="server-fetch-err">{error}</InlineError>}</div>
    </div>
  );
  return <EmptyState title={t('pages.server.fetch.empty')} action={way}>{t('pages.server.fetch.empty_sub')}</EmptyState>;
}
