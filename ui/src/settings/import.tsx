// Settings → Import: bring the history along from another tracker, a card for each. Only one import can run at a time,
// so a card whose own import is not the one going says so rather than offering a drop zone.

import { type DragEvent, type KeyboardEvent, useEffect, useRef, useState } from 'react';
import { Status } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { InlineError } from '@/components/ui/field';
import { Icon } from '@/components/ui/icon';
import { Meter } from '@/components/ui/meter';
import { Spinner } from '@/components/ui/spinner';
import { cn } from '@/finui/cn';
import { api } from '@/lib/api';
import { useData } from '@/lib/data';
import { bytes, dateTime, num, relTime } from '@/lib/format';
import { t, tNode } from '@/lib/i18n';
import { can } from '@/lib/state';
import { useShared } from '@/lib/store';
import {
  isRunning,
  Problem,
  type SettingsSection,
  type Task,
  useArrival,
  useChanged,
  useSave,
  useTasks,
} from './common';
import { askHeld, type Held, hold, type Importer, startUpload, type Upload, upload, useHeld } from './import-upload';
import { WiringBoard } from './wiring';

interface Given extends Pick<Importer, 'key' | 'task' | 'name' | 'accept' | 'pattern' | 'board'> {
  steps: [step: string, ...names: string[]][];
  rows: string[];
}

const importer = ({ key, name, steps, rows, ...given }: Given): Importer => ({
  ...given,
  key,
  name,
  endpoint: `/import/${key}`,
  title: t('settings.import.title', { name }),
  file: t(`settings.import.${key}.file`),
  sub: t(`settings.import.${key}.sub`),
  note: t(`settings.import.${key}.note`),
  steps: steps.map(([step, ...names]) => ({ key: `settings.import.${key}.step.${step}`, names })),
  rows: rows.map((row) => ({ key: row, label: t(`settings.import.result.${row}`) })),
});

const IMPORTERS: Importer[] = [
  importer({
    key: 'jellystat',
    name: 'Jellystat',
    task: 'import',
    accept: '.jsonl,.json,application/json',
    pattern: /\.(jsonl|json)$/i,
    steps: [
      ['open'],
      ['settings_backup', 'Settings', 'Backup'],
      ['only_activity', 'Activity'],
      ['under_settings', 'Settings'],
      ['start_backup'],
      ['back_to_backups', 'Backups'],
      ['download', 'Actions', 'Download'],
      ['upload'],
    ],
    rows: [
      'plays_imported',
      'plays_skipped',
      'unreadable_rows',
      'users',
      'libraries',
      'items',
      'seasons',
      'episodes',
      'item_info',
    ],
  }),
  importer({
    key: 'streamystats',
    name: 'Streamystats',
    task: 'import_streamystats',
    accept: '.json,application/json',
    pattern: /\.json$/i,
    steps: [
      ['open'],
      ['settings_backup_import', 'Settings', 'Backup & Import'],
      ['scroll_to', 'Backup & Restore'],
      ['click_download', 'Download Backup'],
      ['upload'],
    ],
    rows: ['plays_imported', 'plays_skipped', 'unreadable_rows', 'marked_watched', 'users', 'sessions_read'],
  }),
  importer({
    key: 'tautulli',
    name: 'Tautulli',
    task: 'import_tautulli',
    accept: '.db,.zip,application/zip',
    pattern: /\.(db|zip)$/i,
    board: true,
    steps: [
      ['open'],
      ['settings_import_backups', 'Settings', 'Import & Backups'],
      ['backup_database', 'Backup Database'],
      ['find_it', 'backups', '/config'],
      ['newest', 'tautulli.backup-…', 'config.backup-…'],
      ['copy'],
      ['upload_then_wire'],
    ],
    rows: [
      'plays_imported',
      'plays_extended',
      'plays_skipped',
      'unreadable_rows',
      'users_wired',
      'not_wired',
      'other_media',
    ],
  }),
];
/** Told only when there are any. */
const IF_ANY = ['unreadable_rows', 'plays_extended'];
/** What holds something between an upload and its import. */
const WITH_BOARD = IMPORTERS.filter((one) => one.board);

/** How long an import is waited for after its file has arrived. */
const STARTS_WITHIN_MS = 15_000;
const hasArrived = (file: Upload | null) => !!file?.doneAt && Date.now() - file.doneAt < STARTS_WITHIN_MS;

function ImportSection() {
  const file = useShared(upload);
  const tasks = useTasks((task) => hasArrived(file) || IMPORTERS.some((one) => isRunning(task(one.task))));
  const missing = useData<{ missing: unknown[] }>((signal) => api.get('/library/missing', null, { signal }));
  const running = IMPORTERS.find((one) => isRunning(tasks.task(one.task)));
  const ask = () => WITH_BOARD.forEach(askHeld);

  useArrival();
  useEffect(ask, []);
  useChanged(file?.active, tasks.refresh); // arrived, refused or cancelled: the server knows what became of it
  // An import that finishes may have left titles that did not match, or matched some that had not.
  const finished = tasks.data && IMPORTERS.map(({ task }) => finishedAt(tasks.task(task))).join(' ');
  useChanged(finished, () => {
    void missing.reload();
    ask();
  });

  return (
    <>
      {IMPORTERS.map((one) => (
        <Card key={one.key} id={`import-${one.key}`} title={one.title} sub={one.sub}>
          <ImportCard
            importer={one}
            task={tasks.task(one.task)}
            file={file?.importer === one.key ? file : null}
            elsewhere={!!running && running !== one}
            refresh={tasks.refresh}
          />
        </Card>
      ))}
      <UnlinkedPointer count={missing.data?.missing.length ?? 0} />
    </>
  );
}

const finishedAt = (task: Task | undefined) => (task?.state === 'ok' ? task.finished_at : null);

/** What an import could not match is linked under Settings → Unlinked media: said here while there is any. */
function UnlinkedPointer({ count }: { count: number }) {
  const link = <a href="/settings/unlinked">{t('settings.import.unlinked_link')}</a>;
  return (
    <Card id="import-unlinked" title={t('settings.sections.unlinked.label')} hidden={!count}>
      {count > 0 && <p className="fui-field__help">{tNode('settings.import.unlinked', { count, link })}</p>}
    </Card>
  );
}

// ---------------------------------------------------------------- one tracker's card

interface ImportCardProps {
  importer: Importer;
  task: Task | undefined;
  /** Its upload, the last there was. */
  file: Upload | null;
  /** Another import runs: this card must not offer to start a second one. */
  elsewhere: boolean;
  refresh: () => Promise<void>;
}

function ImportCard({ importer, task, file, elsewhere, refresh }: ImportCardProps) {
  const { key, endpoint, name, steps, note } = importer;
  const { board, misplaced } = useHeld(key);
  const running = isRunning(task);

  // The board takes the whole card: the wires need the width, and the steps before it are done by now.
  if (board && !running && !file?.active) {
    return (
      <div>
        <h3 className="section-label">{t('settings.import.connect_wires')}</h3>
        <WiringBoard
          board={board}
          onImport={async (wires) => {
            await api.post(`${endpoint}/run`, { wires });
            await refresh();
            hold(key, { board: null });
          }}
          onReset={async () => {
            await api.del(endpoint).catch(() => {});
            hold(key, { board: null });
          }}
        />
      </div>
    );
  }

  const arrived = hasArrived(file) && (task?.started_at ?? null) === file?.startedBefore;
  function stage() {
    if (file?.active) return <Uploading file={file} />;
    if (running || arrived) return <Importing task={running ? task : undefined} />;
    return <Offer importer={importer} task={task} file={file} elsewhere={elsewhere} misplaced={misplaced} />;
  }
  return (
    <div>
      <div className="import-cols">
        <div>
          <h3 className="section-label">{t('settings.import.export_from', { name })}</h3>
          <ol className="steps">
            {steps.map((step) => (
              <li key={step.key}>{tNode(step.key, inStrong(step.names))}</li>
            ))}
          </ol>
        </div>
        <div>
          <h3 className="section-label">{t('settings.import.upload_backup')}</h3>
          {stage()}
          <p className="fui-field__help import-note">
            <Icon name="info" size={13} /> {note}
          </p>
        </div>
      </div>
    </div>
  );
}

/** The names in a step, for its {a}, {b} and {c}. */
const inStrong = (names: string[]) => Object.fromEntries(names.map((name, i) => ['abc'[i]!, <strong>{name}</strong>]));

function Uploading({ file: { fileName, share, loaded, total, abort } }: { file: Upload }) {
  return (
    <div className="import-stage" role="status">
      <div className="import-stage-title">{t('settings.import.uploading', { file: fileName })}</div>
      <Meter wide label={t('settings.import.upload_progress')} value={share} />
      <div className="import-stage-row">
        <span className="mono">
          {t('settings.import.upload_line', {
            percent: Math.round(share * 100),
            loaded: bytes(loaded),
            total: bytes(total),
          })}
        </span>
        <Button size="sm" onClick={abort}>
          {t('settings.import.cancel_upload')}
        </Button>
      </div>
      <p className="fui-field__help">{t('settings.import.keep_open')}</p>
    </div>
  );
}

/** The import going on, or (without a `task`) about to. */
function Importing({ task }: { task?: Task }) {
  const progress = task?.progress;
  return (
    <div className="import-stage" role="status">
      <div className="import-stage-title">
        <Spinner size={14} />
        {task ? t('settings.import.importing') : t('settings.import.upload_complete')}
      </div>
      <Meter wide label={t('settings.import.import_progress')} value={progress ?? 0} indeterminate={progress == null} />
      <div className="mono import-msg" aria-live="polite">
        {task ? task.message || t('settings.import.reading') : t('settings.import.starting')}
      </div>
      <p className="fui-field__help">{t('settings.import.safe_to_leave')}</p>
    </div>
  );
}

interface OfferProps
  extends Pick<ImportCardProps, 'importer' | 'task' | 'file' | 'elsewhere'>, Pick<Held, 'misplaced'> {}

/** The drop zone, and what came of the last import. */
function Offer({ importer, task, file, elsewhere, misplaced }: OfferProps) {
  const { key, name } = importer;
  const [refused, setRefused] = useState<string | null>(null);

  function choose(chosen: File) {
    const wrong = whyNot(chosen, importer);
    setRefused(wrong);
    if (!wrong) void startUpload(chosen, importer, task?.started_at ?? null);
  }

  return (
    <>
      <DropZone importer={importer} disabled={elsewhere} onFile={choose} />
      {refused && <InlineError id={`import-local-err-${key}`}>{refused}</InlineError>}
      {file?.error && (
        <InlineError id={`import-upload-err-${key}`}>
          {t('settings.import.upload_failed', { error: file.error })}
        </InlineError>
      )}
      {task?.state === 'ok' && task.result && <Finished importer={importer} task={task} />}
      {task?.state === 'error' && (
        <div className="import-result">
          <InlineError id={`import-task-err-${key}`}>
            {t('settings.import.failed', { error: task.error || task.message || t('settings.import.unknown_error') })}
          </InlineError>
          <p className="fui-field__help">{t('settings.import.nothing_half', { name })}</p>
        </div>
      )}
      {misplaced > 0 && <Misplaced importer={importer} count={misplaced} />}
    </>
  );
}

function whyNot(file: File, { pattern, name, file: what }: Importer): string | null {
  if (!pattern.test(file.name)) return t('settings.import.wrong_file', { file: file.name, name, what });
  return file.size ? null : t('settings.import.empty_file', { name });
}

interface DropZoneProps {
  importer: Importer;
  disabled: boolean;
  onFile: (file: File) => void;
}

function DropZone({ importer: { key, name, accept, file }, disabled, onFile }: DropZoneProps) {
  const input = useRef<HTMLInputElement>(null);
  const [over, setOver] = useState(false);

  const live = !disabled && {
    onKeyDown(e: KeyboardEvent) {
      if (e.key !== 'Enter' && e.key !== ' ') return;
      e.preventDefault();
      input.current!.click();
    },
    onDragOver(e: DragEvent) {
      e.preventDefault();
      setOver(true);
    },
    onDragLeave: () => setOver(false),
    onDrop(e: DragEvent) {
      e.preventDefault();
      setOver(false);
      const dropped = e.dataTransfer.files[0];
      if (dropped) onFile(dropped);
    },
  };

  return (
    <>
      <input
        ref={input}
        type="file"
        accept={accept}
        className="sr-only"
        id={`import-file-${key}`}
        tabIndex={-1}
        onChange={(e) => {
          const chosen = e.currentTarget.files?.[0];
          if (chosen) onFile(chosen);
          e.currentTarget.value = ''; // so the same file can be chosen again
        }}
      />
      <label
        className={cn('dropzone', disabled && 'is-disabled', over && 'is-over')}
        htmlFor={disabled ? undefined : `import-file-${key}`}
        tabIndex={disabled ? -1 : 0}
        role="button"
        aria-disabled={disabled || undefined}
        aria-label={t('settings.import.choose_aria', { name })}
        {...live}
      >
        <Icon name="upload" size={20} />
        <span className="dropzone-title">
          {disabled ? t('settings.import.another_running') : t('settings.import.drop_here', { name })}
        </span>
        <span className="dropzone-sub">
          {disabled ? t('settings.import.one_at_a_time') : t('settings.import.or_click', { what: file })}
        </span>
      </label>
    </>
  );
}

function Finished({ importer, task: { result, message, finished_at } }: { importer: Importer; task: Task }) {
  const rows = importer.rows.filter(({ key }) => result[key] != null && (!IF_ANY.includes(key) || result[key] > 0));
  return (
    <div className="import-result">
      <Status tone="good">
        {t('settings.import.finished')}
        {!!finished_at && (
          <span className="muted mono" title={dateTime(finished_at)}>
            {' '}
            {relTime(finished_at)}
          </span>
        )}
      </Status>
      {message && <p className="fui-field__help">{message}</p>}
      <table className="fui-data-table fui-data-table--dense result-table">
        <tbody>
          {rows.map(({ key, label }) => (
            <tr key={key}>
              <th scope="row">{label}</th>
              <td className="mono r">{num(result[key])}</td>
            </tr>
          ))}
        </tbody>
      </table>
      <Button size="sm" href="/">
        {t('settings.import.see_stats')}
        <Icon name="chevronRight" size={14} />
      </Button>
    </div>
  );
}

/** Plays of the last import that somebody else has too, from an import with another wire: asked about until answered. */
function Misplaced({ importer: { key, endpoint }, count }: { importer: Importer; count: number }) {
  const answering = useSave();
  const [trashed, setTrashed] = useState(false);
  const answer = (trash: boolean) => {
    setTrashed(trash);
    return answering.run(async () => {
      await api.post(`${endpoint}/misplaced`, { trash });
      hold(key, { misplaced: 0 });
    });
  };
  const busy = answering.busy && t('common.loading');

  return (
    <div className="import-result import-misplaced" role="status">
      <p className="fui-field__help">{t('settings.import.misplaced', { count })}</p>
      <div className="import-stage-row">
        <Button size="sm" busy={trashed && busy} onClick={() => answer(true)}>
          <Icon name="trash" size={14} />
          {t('settings.import.misplaced_trash')}
        </Button>
        <Button size="sm" variant="ghost" busy={!trashed && busy} onClick={() => answer(false)}>
          {t('settings.import.misplaced_keep')}
        </Button>
      </div>
      <Problem id="import-misplaced-err">{answering.error?.message}</Problem>
    </div>
  );
}

export const imports: SettingsSection = {
  key: 'import',
  label: t('settings.sections.import.label'),
  sub: t('settings.sections.import.sub'),
  group: t('settings.groups.data'),
  icon: 'upload',
  visible: () => can('manage') && can('see_everyone'), // an import writes other people's history
  entries: IMPORTERS.map(({ key, name, title }) => ({
    id: `import-${key}`,
    label: title,
    hint: `${name} ${t('settings.import.find_hint')}`,
  })),
  Section: ImportSection,
};
