// Settings → Backups: the history, settings and permissions in one file. Jellyfin administrators only.

import { type ChangeEvent, type FormEvent, useState } from 'react';
import { Status } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { type Column, PlainTable } from '@/components/ui/data-table';
import { ErrorState } from '@/components/ui/error';
import { InlineError } from '@/components/ui/field';
import { Icon } from '@/components/ui/icon';
import { SettingRow } from '@/components/ui/setting-row';
import { SkeletonRows } from '@/components/ui/skeleton';
import { toast } from '@/components/ui/toast';
import { api, type ApiError, uploadRaw } from '@/lib/api';
import { useData } from '@/lib/data';
import { bytes, dateTime, relTime, untilText } from '@/lib/format';
import { t, tNode } from '@/lib/i18n';
import { isAdmin } from '@/lib/state';
import {
  Confirm,
  couldntSave,
  FormActions,
  isRunning,
  JobProgress,
  Problem,
  ProgressLine,
  SettingsCard,
  type SettingsSection,
  type Task,
  useArrival,
  useFinished,
  useForm,
  useSave,
  useSettings,
  useTasks,
} from './common';

interface Backup {
  name: string;
  created_at: number;
  size_bytes: number;
}
interface DeletedBackup extends Backup {
  purge_at: number;
}
interface BackupList {
  backups: Backup[];
  deleted?: DeletedBackup[];
  /** The job has a trigger. */
  scheduled: boolean;
  next_at?: number | null;
}

const iso = (seconds: number) => new Date(seconds * 1000).toISOString();

function BackupsSection() {
  const settings = useSettings();
  return (
    <SettingsCard
      view={settings}
      skeleton={2}
      id="backups"
      title={t('settings.sections.backups.label')}
      sub={t('settings.backups.card_sub')}
      bodyClass="net-stack"
    >
      {(now) => <Backups keep={now.backup_keep} onSave={settings.save} onRestored={settings.reload} />}
    </SettingsCard>
  );
}

interface BackupsProps {
  /** How many are kept. */
  keep: number;
  onSave: (patch: { backup_keep: number }) => Promise<unknown>;
  /** A restore may have replaced the settings. */
  onRestored: () => void;
}

function Backups({ keep, onSave, onRestored }: BackupsProps) {
  const list = useData<BackupList>((signal) => api.get('/backups', null, { signal }));
  const tasks = useTasks();
  const writing = tasks.task('backup'),
    restoring = tasks.task('restore');
  const [error, setError] = useState<string | null>(null);
  const [withSettings, setWithSettings] = useState(true);
  const upload = useUpload(withSettings, tasks.refresh);
  const busy = isRunning(writing) || isRunning(restoring) || !!upload.file;

  useArrival(list.data !== undefined);
  // The list changes when a backup finishes, and nearly everything does when a restore does.
  useFinished(writing, list.reload);
  useFinished(restoring, () => {
    void list.reload();
    onRestored();
  });

  async function act(request: () => Promise<unknown>) {
    setError(null);
    upload.forgetError();
    try {
      await request();
    } catch (e) {
      setError((e as ApiError).message);
    }
    await tasks.refresh();
    await list.reload();
  }
  const setDeleted = (name: string, deleted: boolean) => api.put(`/backups/${name}`, { deleted });

  /** Into the trash, and the toast that takes it back out. */
  const remove = ({ name, created_at }: Backup) =>
    act(async () => {
      await setDeleted(name, true);
      toast({
        text: t('settings.backups.deleted_toast', { date: dateTime(created_at) }),
        action: t('settings.backups.undo'),
        onAction: () => void act(() => setDeleted(name, false)),
      });
    });
  const restore = ({ name }: Backup) => act(() => api.post(`/backups/${name}/restore?settings=${withSettings}`));

  if (list.error) return <ErrorState error={list.error} onRetry={list.reload} />;
  if (!list.data) return list.waiting && <SkeletonRows count={2} />;
  const { backups, deleted = [], scheduled } = list.data;
  const failed = error ?? upload.error;

  return (
    <>
      <div className="backup-head">
        <WhenWritten keep={keep} list={list.data} />
        <Button disabled={busy} onClick={() => act(() => api.post('/backups'))}>
          <Icon name="plus" size={13} />
          {t('settings.backups.back_up_now')}
        </Button>
      </div>
      <JobProgress task={writing} label={t('settings.backups.backup_progress')} />
      {writing?.state === 'error' && writing.error && (
        <InlineError id="backup-err">{t('settings.backups.backup_failed', { error: writing.error })}</InlineError>
      )}
      <PlainTable
        className="backups"
        rows={backups}
        rowKey={({ name }) => name}
        columns={[
          { key: 'made', header: t('settings.backups.made'), cell: (backup) => <Made {...backup} /> },
          {
            key: 'size',
            header: t('settings.backups.size'),
            align: 'right',
            className: 'mono',
            cell: ({ size_bytes }) => bytes(size_bytes),
          },
          actions((backup) => (
            <BackupActions
              backup={backup}
              busy={busy}
              withSettings={withSettings}
              onDelete={() => remove(backup)}
              onRestore={() => restore(backup)}
            />
          )),
        ]}
        empty={
          <p className="fui-field__help">
            {scheduled ? t('settings.backups.empty_scheduled') : t('settings.backups.empty_unscheduled')}
          </p>
        }
      />
      {failed && <InlineError id="backups-err">{failed}</InlineError>}
      {deleted.length > 0 && (
        <RecentlyDeleted backups={deleted} busy={busy} onUndelete={({ name }) => act(() => setDeleted(name, false))} />
      )}
      <div className="fui-field" id="restore">
        <div className="fui-setting-row__label">{t('settings.backups.restore_title')}</div>
        <p className="fui-field__help">{t('settings.backups.restore_help')}</p>
        {upload.file ? (
          <ProgressLine label={t('settings.backups.upload_progress')} value={upload.share}>
            {t('settings.backups.uploading', { file: upload.file, percent: Math.round(upload.share * 100) })}
          </ProgressLine>
        ) : (
          <div className="backup-restore">
            <input
              type="file"
              className="sr-only"
              id="restore-file"
              accept=".gz,.jsonl,application/gzip"
              tabIndex={-1}
              onChange={upload.choose}
            />
            <Button as="label" disabled={busy} htmlFor={busy ? undefined : 'restore-file'}>
              <Icon name="upload" size={13} />
              {t('settings.backups.choose_file')}
            </Button>
            <label className="fui-field__check">
              <input
                type="checkbox"
                checked={withSettings}
                onChange={(e) => setWithSettings(e.currentTarget.checked)}
              />
              <span>{t('settings.backups.also_settings')}</span>
            </label>
          </div>
        )}
        <JobProgress task={restoring} label={t('settings.backups.restore_progress')} />
        <RestoreOutcome task={restoring} />
      </div>
      <KeepForm keep={keep} onSave={onSave} onSaved={list.reload} />
    </>
  );
}

/** A backup file on its way here: its name while it is, how much of it has arrived, and why it did not. */
function useUpload(withSettings: boolean, onSent: () => Promise<void>) {
  const [file, setFile] = useState<string | null>(null);
  const [share, setShare] = useState(0);
  const [error, setError] = useState<string | null>(null);

  async function choose(e: ChangeEvent<HTMLInputElement>) {
    const chosen = e.currentTarget.files?.[0];
    if (!chosen) return;
    setFile(chosen.name);
    setShare(0);
    setError(null);
    try {
      await uploadRaw(`/backups/restore?settings=${withSettings}`, chosen, setShare).promise;
    } catch (e) {
      const { status, message } = e as ApiError;
      setError(status === 413 ? t('settings.backups.too_large') : message);
    }
    await onSent();
    setFile(null);
  }
  return { file, share, error, choose, forgetError: () => setError(null) };
}

/** When they are written, how many are kept, and where they are. */
function WhenWritten({ keep, list: { scheduled, next_at } }: { keep: number; list: BackupList }) {
  const schedule = (words: string) => <a href="/settings/tasks/backup">{words}</a>;
  const sentence = `settings.backups.${keep === 1 ? 'head_single' : 'head'}${next_at ? '_next' : ''}`;

  return (
    <p className="fui-field__help">
      {scheduled
        ? tNode(sentence, {
            link: schedule(t('settings.backups.head_link')),
            count: keep,
            next: next_at ? <span title={dateTime(next_at)}>{untilText(next_at)}</span> : '',
          })
        : tNode('settings.backups.head_unscheduled', {
            link: schedule(t('settings.backups.head_unscheduled_link')),
          })}{' '}
      {tNode('settings.backups.folder', { folder: <span className="mono">backups</span> })}
    </p>
  );
}

/** The last column of both tables. */
const actions = <Row extends Backup>(cell: Column<Row>['cell']): Column<Row> => ({
  key: 'actions',
  header: <span className="sr-only">{t('settings.backups.actions')}</span>,
  sort: false,
  cell: (row) => <div className="backup-actions">{cell(row)}</div>,
});

const Made = ({ name, created_at }: Backup) => (
  <span className="when-cell">
    <time dateTime={iso(created_at)} title={name}>
      {dateTime(created_at)}
    </time>
    <span className="cell-sub mono">{relTime(created_at)}</span>
  </span>
);

interface BackupActionsProps {
  backup: Backup;
  busy: boolean;
  withSettings: boolean;
  onDelete: () => Promise<void>;
  onRestore: () => Promise<void>;
}

function BackupActions({ backup: { name, created_at }, busy, withSettings, onDelete, onRestore }: BackupActionsProps) {
  const [asking, setAsking] = useState<'delete' | 'restore' | null>(null);
  const cancel = () => setAsking(null);
  const answer = (act: () => Promise<void>) => async () => {
    await act();
    cancel();
  };

  if (asking === 'delete') {
    return (
      <Confirm
        question={t('settings.backups.delete_ask')}
        yes={t('settings.backups.delete')}
        onYes={answer(onDelete)}
        onCancel={cancel}
      />
    );
  }
  if (asking === 'restore') {
    return (
      <Confirm
        variant="primary"
        question={withSettings ? t('settings.backups.restore_ask_settings') : t('settings.backups.restore_ask')}
        yes={t('settings.backups.restore')}
        onYes={answer(onRestore)}
        onCancel={cancel}
      />
    );
  }
  return (
    <>
      <Button size="sm" href={`/api/backups/${name}`} download={name}>
        <Icon name="upload" size={12} className="flip-v" />
        {t('settings.backups.download')}
      </Button>
      <Button size="sm" variant="ghost" disabled={busy} onClick={() => setAsking('restore')}>
        {t('settings.backups.restore')}
      </Button>
      <Button
        variant="icon"
        aria-label={t('settings.backups.delete_aria', { date: dateTime(created_at) })}
        title={t('settings.backups.delete')}
        disabled={busy}
        onClick={() => setAsking('delete')}
      >
        <Icon name="trash" size={14} />
      </Button>
    </>
  );
}

interface RecentlyDeletedProps {
  backups: DeletedBackup[];
  busy: boolean;
  onUndelete: (backup: Backup) => void;
}

function RecentlyDeleted({ backups, busy, onUndelete }: RecentlyDeletedProps) {
  return (
    <div className="fui-field" id="backups-deleted">
      <div className="fui-setting-row__label">{t('settings.backups.recently_deleted')}</div>
      <p className="fui-field__help">{t('settings.backups.deleted_help')}</p>
      <PlainTable
        className="backups backups-deleted"
        rows={backups}
        rowKey={({ name, purge_at }) => `${name} ${purge_at}`}
        columns={[
          {
            key: 'made',
            header: t('settings.backups.made'),
            cell: ({ name, created_at }) => (
              <time dateTime={iso(created_at)} title={name}>
                {dateTime(created_at)}
              </time>
            ),
          },
          {
            key: 'purged',
            header: t('settings.backups.removed_for_good'),
            cell: ({ purge_at }) => <time dateTime={iso(purge_at)}>{dateTime(purge_at)}</time>,
          },
          {
            key: 'size',
            header: t('settings.backups.size'),
            align: 'right',
            className: 'mono',
            cell: ({ size_bytes }) => bytes(size_bytes),
          },
          actions((backup) => (
            <Button size="sm" disabled={busy} onClick={() => onUndelete(backup)}>
              <Icon name="refresh" size={13} />
              {t('settings.backups.undelete')}
            </Button>
          )),
        ]}
      />
    </div>
  );
}

/** What the last restore did. */
function RestoreOutcome({ task }: { task: Task | undefined }) {
  if (task?.state === 'error' && task.error) {
    return <InlineError id="restore-err">{t('settings.backups.restore_failed', { error: task.error })}</InlineError>;
  }
  if (task?.state !== 'ok' || !task.result) return null;
  const { plays_imported, plays_skipped, settings_restored } = task.result;
  const count = { count: plays_imported, skipped: plays_skipped };
  return (
    <Status tone="good" line>
      {settings_restored ? t('settings.backups.restored_settings', count) : t('settings.backups.restored', count)}
    </Status>
  );
}

interface KeepFormProps extends Pick<BackupsProps, 'keep' | 'onSave'> {
  onSaved: () => Promise<void>;
}

/** When they are written, which the job's own page decides, and how many are kept. */
function KeepForm({ keep, onSave, onSaved }: KeepFormProps) {
  const form = useForm<'keep'>('f-backup');
  const saving = useSave();

  async function submit(e: FormEvent) {
    e.preventDefault();
    const typed = form.text('keep'),
      count = Number(typed);
    if (!/^\d+$/.test(typed) || count < 1 || count > 100)
      return form.refuse({ keep: t('settings.backups.keep_invalid') });
    form.accept();
    await saving.run(async () => {
      await onSave({ backup_keep: count });
      await onSaved();
    });
  }

  return (
    <form ref={form.ref} className="fui-setting-row__rows" noValidate onSubmit={submit}>
      <SettingRow
        id="backup-schedule"
        label={t('settings.backups.when_written')}
        help={t('settings.backups.when_written_help')}
      >
        <Button size="sm" href="/settings/tasks/backup">
          <Icon name="clock" size={13} />
          {t('settings.backups.schedule')}
        </Button>
      </SettingRow>
      <SettingRow
        id="backup_keep"
        label={t('settings.backups.keep_newest')}
        labelFor="f-backup-keep"
        help={t('settings.backups.keep_help')}
      >
        <div className="fui-field__row">
          <input
            className="fui-field__input fui-field__input--num mono"
            type="text"
            inputMode="numeric"
            id="f-backup-keep"
            autoComplete="off"
            aria-describedby="backup_keep-help"
            defaultValue={keep}
          />
          <span className="unit">{t('settings.backups.keep_unit')}</span>
        </div>
      </SettingRow>
      <FormActions busy={saving.busy} saved={saving.saved}>
        {t('common.save')}
      </FormActions>
      <Problem id="bk-e">{form.errors.keep || couldntSave(saving.error)}</Problem>
    </form>
  );
}

export const backups: SettingsSection = {
  key: 'backups',
  label: t('settings.sections.backups.label'),
  sub: t('settings.sections.backups.sub'),
  group: t('settings.groups.data'),
  icon: 'database',
  visible: () => isAdmin(),
  entries: [
    { id: 'backups', label: t('settings.backups.back_up_now'), hint: t('settings.backups.hint.backups') },
    { id: 'restore', label: t('settings.backups.restore_title'), hint: t('settings.backups.hint.restore') },
    { id: 'backup-schedule', label: t('settings.backups.when_written'), hint: t('settings.backups.hint.schedule') },
    { id: 'backup_keep', label: t('settings.backups.keep_newest'), hint: t('settings.backups.hint.keep') },
    { id: 'backups-deleted', label: t('settings.backups.recently_deleted'), hint: t('settings.backups.hint.deleted') },
  ],
  Section: BackupsSection,
};
