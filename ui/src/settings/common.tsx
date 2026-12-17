// What the sections of Settings share: the two answers most of them read, and the few shapes everything on the page has.
//
//   <SettingsCard>   a card that shows something once the settings are there
//   <SwitchRow>      a switch that saves itself, and goes back if that fails
//   <NumberForm>     whole numbers, saved together
//   useForm()        a form, and what was wrong with each of its fields
//   useSave()        saving, and what to say about it: <SavedNote>, <Problem>
//   <Confirm>        the question before something that goes
//   <JobProgress>    how far a running job has come

import { type ComponentType, type FormEvent, type ReactNode, useEffect, useRef, useState } from 'react';
import { Button } from '@/components/ui/button';
import { Card, type CardProps } from '@/components/ui/card';
import { ErrorState } from '@/components/ui/error';
import { InlineError } from '@/components/ui/field';
import { Icon } from '@/components/ui/icon';
import { Meter } from '@/components/ui/meter';
import { reveal, type Section } from '@/components/ui/sections';
import { SettingRow } from '@/components/ui/setting-row';
import { SkeletonRows } from '@/components/ui/skeleton';
import { Spinner } from '@/components/ui/spinner';
import { Toggle } from '@/components/ui/toggle';
import { cn } from '@/finui/cn';
import { api, type ApiError } from '@/lib/api';
import { useData, type View } from '@/lib/data';
import { useEvery, useLatest, useSignal } from '@/lib/hooks';
import { t } from '@/lib/i18n';
import type { PageProps } from '@/lib/router';

/** Something the finder in the page's header can lead to: the id of a row or a card, and words that find it. */
export interface SettingsEntry {
  id: string;
  label: string;
  hint?: string;
  /** Only where the section draws it. */
  visible?: () => boolean;
}

/** One section of Settings: where it stands in the list, what the finder knows of it, and what it draws. */
export interface SettingsSection extends Section {
  label: string;
  /** A line under the page's title. */
  sub: string;
  visible: () => boolean;
  entries: SettingsEntry[];
  Section: ComponentType<PageProps>;
}

// ---------------------------------------------------------------- what the sections read

/** The server's settings. `save` changes the ones given, and what is shown follows the answer. */
export function useSettings() {
  const view = useData<any>((signal) => api.get('/settings', null, { signal }));
  const save = async (patch: Record<string, unknown>) => view.show(await api.put('/settings', patch));
  return { ...view, save };
}

export interface Trigger {
  type: string;
  at_min?: number;
  day?: number;
  every_s?: number;
  limit_s?: number | null;
}

/** A job FinStats does by itself, as `/api/tasks` tells of it. */
export interface Task {
  id: string;
  state: 'idle' | 'running' | 'ok' | 'error';
  message?: string | null;
  /** From 0 to 1; null while nobody knows. */
  progress?: number | null;
  started_at?: number | null;
  finished_at?: number | null;
  error?: string | null;
  result?: any;
  /** Can be started by hand. */
  runnable?: boolean;
  schedulable?: boolean;
  triggers: Trigger[];
  /** Somebody changed its triggers. */
  custom?: boolean;
  next_at?: number | null;
  can: { limit?: boolean; after_scan?: boolean };
}

export interface Tasks {
  tasks: Task[];
  collector?: any;
  db?: any;
  time_zone?: string | null;
}

export const isRunning = (task: Task | undefined) => task?.state === 'running';

/** FinStats' jobs, read again every ten seconds, and every two while one runs. `hurry` may ask for every second. */
export function useTasks(hurry: (task: (id: string) => Task | undefined) => boolean = () => false) {
  const signal = useSignal();
  const view = useData<Tasks>((signal) => api.get('/tasks', null, { signal }));
  const task = (id: string) => view.data?.tasks.find((one) => one.id === id);

  /** Read them now: something was just started. One that fails leaves what is shown for the next to replace. */
  async function refresh() {
    try {
      view.show(await api.get('/tasks', null, { signal }));
    } catch {
      /* the next read will */
    }
  }
  const calm = view.data?.tasks.some(isRunning) ? 2000 : 10000;
  useEvery(refresh, hurry(task) ? 1000 : calm);
  return { ...view, task, refresh };
}

/** Calls `fn` when `value` becomes another one. Not for the first there is, nor for one that went missing. */
export function useChanged<T>(value: T | undefined, fn: () => void): void {
  const before = useRef(value);
  const latest = useLatest(fn);
  useEffect(() => {
    if (value === undefined) return;
    if (before.current !== undefined) latest.current();
    before.current = value;
  }, [value]);
}

/** Calls `fn` when the job, which was running, no longer is. */
export function useFinished(task: Task | undefined, fn: () => void): void {
  useChanged(task && isRunning(task), () => {
    if (!isRunning(task)) fn();
  });
}

/** Shows the row the address names (`/settings/backups#restore`), once the section has `drawn` it. */
export function useArrival(drawn = true): void {
  useEffect(() => {
    const id = location.hash.slice(1);
    if (drawn && id) reveal(id);
  }, [drawn]);
}

// ---------------------------------------------------------------- a card of settings

interface SettingsCardProps<T> extends Omit<CardProps, 'children'> {
  /** What it waits for. */
  view: View<T>;
  /** How many grey rows stand in for it meanwhile. */
  skeleton?: number;
  /** Of a box around its content, when it takes one. */
  bodyClass?: string;
  children: (data: T) => ReactNode;
}

/** A card about something that has to be read first. What could not be read says so in its place, with a way to try again. */
export function SettingsCard<T>({ view, skeleton = 3, bodyClass, children, ...card }: SettingsCardProps<T>) {
  const { data, error, waiting, reload } = view;
  useArrival(data !== undefined);
  if (error) return <ErrorState error={error} onRetry={reload} />;
  const content = data !== undefined ? children(data) : waiting && <SkeletonRows count={skeleton} />;
  return <Card {...card}>{bodyClass ? <div className={bodyClass}>{content}</div> : content}</Card>;
}

// ---------------------------------------------------------------- saving

const SAVED_FOR_MS = 2000;

/** Saving something: whether it is under way, that it went well (for two seconds), or why it did not. */
export function useSave() {
  const [step, setStep] = useState<'idle' | 'busy' | 'saved'>('idle');
  const [error, setError] = useState<ApiError | null>(null);

  useEffect(() => {
    if (step !== 'saved') return;
    const timer = setTimeout(() => setStep('idle'), SAVED_FOR_MS);
    return () => clearTimeout(timer);
  }, [step]);

  /** Answers whether it went well. */
  async function run(save: () => Promise<unknown>): Promise<boolean> {
    setError(null);
    setStep('busy');
    try {
      await save();
      setStep('saved');
      return true;
    } catch (e) {
      setError(e as ApiError);
      setStep('idle');
      return false;
    }
  }
  return { run, busy: step === 'busy', saved: step === 'saved', error };
}

interface SavedNoteProps {
  saved?: boolean;
  /** For what has no button of its own to say it is busy: a switch. */
  busy?: boolean;
  className?: string;
}

/** "Saved", beside what was just saved. */
export function SavedNote({ saved, busy, className }: SavedNoteProps) {
  return (
    <span className={cn('saved-note', className)} aria-live="polite">
      {busy && <Spinner size={12} />}
      {saved && (
        <>
          <Icon name="check" size={13} />
          {t('settings.common.saved')}
        </>
      )}
    </span>
  );
}

export const couldntSave = (error: ApiError | null) =>
  error && t('settings.common.couldnt_save', { reason: error.message });

/** Where something says what went wrong. */
export function Problem({ id, children }: { id: string; children: ReactNode }) {
  return <div>{children && <InlineError id={id}>{children}</InlineError>}</div>;
}

/** Does things one after another, each once the one before it is done: two switches pressed at once would otherwise both
 *  start from what was saved before either, and the second would undo the first. */
export function useInTurn() {
  const last = useRef<Promise<unknown>>(Promise.resolve());
  return <T,>(act: () => Promise<T>): Promise<T> => {
    const mine = last.current.then(act);
    last.current = mine.catch(() => {});
    return mine;
  };
}

// ---------------------------------------------------------------- a switch

interface SwitchRowProps {
  /** The row's. Its error is `<id>-err`. */
  id: string;
  /** The switch's own, where something points at it. */
  switchId?: string;
  label: string;
  help: string;
  checked: boolean;
  hidden?: boolean;
  onSave: (checked: boolean) => Promise<unknown>;
}

/** A setting that takes effect at once: the switch moves when it is pressed, and back if it could not be saved. */
export function SwitchRow({ id, switchId, label, help, checked, hidden, onSave }: SwitchRowProps) {
  const saving = useSave();
  const [pressed, setPressed] = useState<boolean | null>(null);

  async function change(next: boolean) {
    setPressed(next);
    await saving.run(() => onSave(next));
    setPressed((now) => (now === next ? null : now)); // pressed again meanwhile, it is the later press's to answer
  }

  return (
    <SettingRow
      id={id}
      label={label}
      help={help}
      hidden={hidden}
      error={<Problem id={`${id}-err`}>{couldntSave(saving.error)}</Problem>}
    >
      <SavedNote {...saving} />
      <Toggle
        id={switchId}
        checked={pressed ?? checked}
        onChange={change}
        aria-labelledby={`${id}-label`}
        aria-describedby={`${id}-help`}
      />
    </SettingRow>
  );
}

// ---------------------------------------------------------------- a form

/**
 * A form whose inputs hold their own values, read when it is sent, and what was wrong with each, which is said until it
 * is typed in again. The inputs' ids are `<prefix>-<name>`:
 *
 *   const form = useForm<'url' | 'secret'>('conn');
 *   <form ref={form.ref} onSubmit={…}><FormField {...form.field('url')} label="Address" defaultValue={url} /></form>
 *   form.value('url'); form.refuse({ url: 'Enter an address' });
 */
export function useForm<Name extends string>(prefix: string) {
  type Errors = Partial<Record<Name, string | null>>;
  const ref = useRef<HTMLFormElement>(null);
  const [errors, setErrors] = useState<Errors>({});
  const input = (name: string) =>
    ref.current?.elements.namedItem(`${prefix}-${name}`) as HTMLInputElement | null | undefined;

  return {
    ref,
    errors,
    /** To spread on a <FormField>. */
    field: (name: Name) => ({
      id: `${prefix}-${name}`,
      error: errors[name],
      onChange: () => setErrors((was) => (was[name] ? { ...was, [name]: null } : was)),
    }),
    value: (name: string) => input(name)?.value ?? '',
    text: (name: string) => (input(name)?.value ?? '').trim(),
    setValue: (name: string, value: string) => {
      const it = input(name);
      if (it) it.value = value;
    },
    checked: (name: string) => !!input(name)?.checked,
    focus: (name: string) => input(name)?.focus(),
    accept: () => setErrors({}),
    /** Says what is wrong; the first of them gets the focus. */
    refuse(wrong: Errors) {
      setErrors(wrong);
      const first = Object.keys(wrong)[0];
      if (first) input(first)?.focus();
    },
  };
}

interface FieldProps {
  /** The control's. */
  id: string;
  label: string;
  help?: string;
  hidden?: boolean;
  children: ReactNode;
}

/** A labelled control that is no plain input (<FormField> is that): a select. */
export const Field = ({ id, label, help, hidden, children }: FieldProps) => (
  <div className="fui-field" hidden={hidden}>
    <label className="fui-field__label" htmlFor={id}>
      {label}
    </label>
    {children}
    {help && (
      <p className="fui-field__help" id={`${id}-help`}>
        {help}
      </p>
    )}
  </div>
);

interface CheckProps {
  id: string;
  help?: string;
  defaultChecked?: boolean;
  /** Its words. */
  children: ReactNode;
}

/** A tick in a form, and a line under it. */
export const Check = ({ id, help, defaultChecked, children }: CheckProps) => (
  <>
    <label className="fui-field__check">
      <input type="checkbox" id={id} aria-describedby={help && `${id}-help`} defaultChecked={defaultChecked} />
      {children}
    </label>
    {help && (
      <p className="fui-field__help" id={`${id}-help`}>
        {help}
      </p>
    )}
  </>
);

export interface NumberField {
  /** The setting's. */
  key: string;
  label: string;
  unit: string;
  min: number;
  max: number;
  help: string;
}

/** What is wrong with what was typed as a whole number between two others; null when nothing is. */
export function wholeNumberError(typed: string, { min, max }: { min: number; max: number }): string | null {
  if (!/^\d+$/.test(typed)) return t('settings.common.whole_number', { min, max });
  const n = Number(typed);
  return n < min || n > max ? t('settings.common.between', { min, max }) : null;
}

interface NumberFormProps {
  fields: NumberField[];
  settings: Record<string, any>;
  onSave: (patch: Record<string, number>) => Promise<unknown>;
  errorId: string;
}

/** Settings that are whole numbers, a row each, checked here and saved in one request. */
export function NumberForm({ fields, settings, onSave, errorId }: NumberFormProps) {
  const form = useForm('f');
  const saving = useSave();

  async function submit(e: FormEvent) {
    e.preventDefault();
    const typed = fields.map((field) => ({ field, text: form.text(field.key) }));
    const wrong = typed.flatMap(({ field, text }) => {
      const error = wholeNumberError(text, field);
      return error ? [[field.key, error]] : [];
    });
    if (wrong.length) return form.refuse(Object.fromEntries(wrong));
    form.accept();
    const patch = Object.fromEntries(typed.map(({ field, text }) => [field.key, Number(text)]));
    if (await saving.run(() => onSave(patch))) for (const { key } of fields) form.setValue(key, String(patch[key]));
  }

  return (
    <form ref={form.ref} className="fui-setting-row__rows" noValidate onSubmit={submit}>
      {fields.map(({ key, label, help, unit }) => {
        const error = form.errors[key];
        return (
          <SettingRow
            key={key}
            id={key}
            label={label}
            help={help}
            labelFor={`f-${key}`}
            error={<Problem id={`e-${key}`}>{error}</Problem>}
          >
            <div className="fui-field__row">
              <input
                className="fui-field__input fui-field__input--num mono"
                type="text"
                inputMode="numeric"
                id={`f-${key}`}
                name={key}
                defaultValue={String(settings[key] ?? '')}
                autoComplete="off"
                aria-invalid={error ? true : undefined}
                aria-describedby={cn(error && `e-${key}`, `${key}-help`)}
              />
              <span className="unit">{unit}</span>
            </div>
          </SettingRow>
        );
      })}
      <FormActions busy={saving.busy} saved={saving.saved}>
        {t('settings.common.save_changes')}
      </FormActions>
      <Problem id={errorId}>{couldntSave(saving.error)}</Problem>
    </form>
  );
}

/** The end of a form of rows: its one Save, and that it did. */
export function FormActions({ busy, saved, children }: { busy: boolean; saved: boolean; children: ReactNode }) {
  return (
    <div className="form-actions fui-setting-row__actions">
      <Button variant="primary" type="submit" busy={busy && t('settings.common.saving')}>
        {children}
      </Button>
      <SavedNote saved={saved} />
    </div>
  );
}

// ---------------------------------------------------------------- what asks first, and what takes its time

interface ConfirmProps {
  question: string;
  /** The word on the button that does it, and what it says while it is being done. */
  yes: string;
  doing?: string;
  variant?: 'danger' | 'primary';
  /** Never fails: whoever asks says what went wrong. */
  onYes: () => Promise<unknown>;
  onCancel: () => void;
}

/** The question before something goes, in the place of the button that asked for it. */
export function Confirm({ question, yes, doing, variant = 'danger', onYes, onCancel }: ConfirmProps) {
  const [busy, setBusy] = useState(false);

  async function go() {
    setBusy(true);
    await onYes();
    setBusy(false);
  }

  return (
    <>
      <span className="muted">{question}</span>
      <Button size="sm" variant={variant} busy={busy && (doing ?? true)} onClick={go}>
        {yes}
      </Button>
      <Button size="sm" variant="ghost" onClick={onCancel}>
        {t('common.cancel')}
      </Button>
    </>
  );
}

/** How far a job has come, while it runs. */
export function JobProgress({ task, label }: { task: Task | undefined; label: string }) {
  if (!task || !isRunning(task)) return null;
  return (
    <ProgressLine label={label} value={task.progress}>
      {task.message || t('common.working')}
    </ProgressLine>
  );
}

/** A bar, and a line under it; with no `value` nobody knows how far it is. */
export function ProgressLine({
  label,
  value,
  children,
}: {
  label: string;
  value: number | null | undefined;
  children: ReactNode;
}) {
  return (
    <div className="task-progress">
      <Meter wide label={label} value={value ?? 0} indeterminate={value == null} />
      <span className="mono task-msg">{children}</span>
    </div>
  );
}
