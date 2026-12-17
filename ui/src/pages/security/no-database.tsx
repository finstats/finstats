import { useState } from 'react';
import { Button } from '@/components/ui/button';
import { EmptyState } from '@/components/ui/empty';
import { Icon } from '@/components/ui/icon';
import { api } from '@/lib/api';
import { useEvery, useSignal } from '@/lib/hooks';
import { t } from '@/lib/i18n';

const LOOK_AGAIN_MS = 1500;

interface Task { id: string; state?: string; message?: string | null; error?: string | null }

/** Without a geolocation database there are no places: what it is, and for who may, a press that downloads one. */
export function NoDatabase({ canManage, onDownloaded }: { canManage: boolean; onDownloaded: () => unknown }) {
  const signal = useSignal();
  /** How far the download has come, in words; nothing when there is none. */
  const [progress, setProgress] = useState('');
  const [started, setStarted] = useState(false);
  const [error, setError] = useState('');

  function failed(message: string) {
    setProgress('');
    setStarted(false);
    setError(message);
  }

  async function download() {
    setError('');
    setProgress(t('pages.security.downloading'));
    try {
      await api.post('/security/database');
      setStarted(true);
    } catch (e) {
      failed((e as Error).message);
    }
  }

  useEvery(async () => {
    const { tasks }: { tasks: Task[] } = await api.get('/tasks', null, { signal });
    const task = tasks.find((one) => one.id === 'geoip');
    if (task?.state === 'running') setProgress(task.message || t('pages.security.downloading'));
    else if (task?.state === 'error') failed(task.error || t('pages.security.download_failed'));
    else await onDownloaded();
  }, started ? LOOK_AGAIN_MS : null);

  const way = (
    <div className="fui-empty__action">
      {canManage && (
        <Button variant="primary" busy={progress || false} onClick={download}>
          <Icon name="upload" size={14} />
          {t('pages.security.download_database')}
        </Button>
      )}
      <p className="fui-field__help" aria-live="polite">{error}</p>
    </div>
  );
  return (
    <EmptyState title={t('pages.security.no_database_title')} action={way}>
      {t('pages.security.no_database_text')}
    </EmptyState>
  );
}
