// Settings → Tasks: every job FinStats does by itself, when it last ran, and (a click on a row) when it runs, laid out
// the way Jellyfin lays out its scheduled tasks: a list, then a job's own page with its triggers and an "Add trigger"
// dialog. `/settings/tasks` is the list, `/settings/tasks/:task` one job.

import { useRef, useState } from 'react';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { InlineError } from '@/components/ui/field';
import { Icon } from '@/components/ui/icon';
import { SkeletonRows } from '@/components/ui/skeleton';
import { Spinner } from '@/components/ui/spinner';
import { cn } from '@/finui/cn';
import { api, type ApiError } from '@/lib/api';
import { DataView } from '@/lib/data';
import { openDialog } from '@/lib/dialogs';
import { dateTime } from '@/lib/format';
import { t, tNode } from '@/lib/i18n';
import type { PageProps } from '@/lib/router';
import { can, isAdmin, me } from '@/lib/state';
import { AddTrigger } from './add-trigger';
import {
  isRunning,
  JobProgress,
  type SettingsSection,
  type Task,
  type Tasks,
  type Trigger,
  useArrival,
  useInTurn,
  useTasks,
} from './common';
import {
  ADMIN_SCHEDULES,
  GROUPS,
  type Job,
  jobOf,
  JOBS,
  lastRun,
  limitWords,
  nextRun,
  startedFrom,
  triggerWords,
  zoneWords,
} from './task-words';

const TasksSection = ({ params }: PageProps) => (params.task ? <TaskPage id={params.task} /> : <TaskList />);

/** Starting a job by hand. */
function useRun(task: Task, refresh: () => Promise<void>) {
  const [starting, setStarting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function run() {
    setStarting(true);
    setError(null);
    try {
      await api.post(`/tasks/${task.id}/run`);
    } catch (e) {
      const { status, message } = e as ApiError;
      if (status !== 409) setError(message); // running already is what was asked for
    }
    await refresh();
    setStarting(false);
  }
  return { run, running: starting || isRunning(task), error: error && t('settings.tasks.couldnt_start', { error }) };
}

// ---------------------------------------------------------------- the list

function TaskList() {
  const tasks = useTasks();
  useArrival(tasks.data !== undefined);

  return (
    <Card id="tasks" title={t('settings.sections.tasks.label')} sub={t('settings.tasks.list_sub')}>
      <DataView view={tasks} skeleton={<SkeletonRows count={6} />}>
        {(data) => (
          <>
            {GROUPS.map((group) => (
              <TaskGroup key={group} group={group} tasks={data.tasks} refresh={tasks.refresh} />
            ))}
            <p className="fui-field__help task-zone">{zoneWords(data.time_zone)}</p>
          </>
        )}
      </DataView>
    </Card>
  );
}

function TaskGroup({ group, tasks, refresh }: { group: Job['group']; tasks: Task[]; refresh: () => Promise<void> }) {
  const rows = JOBS.filter((job) => job.group === group && (!job.feature || me().features?.[job.feature])).flatMap(
    (job) => {
      const task = tasks.find(({ id }) => id === job.id);
      return task ? [<TaskRow key={job.id} job={job} task={task} refresh={refresh} />] : [];
    },
  );
  if (!rows.length) return null;
  return (
    <div className="task-group">
      <h3 className="task-group-title">{t(`settings.tasks.group.${group}`)}</h3>
      <ul className="task-list">{rows}</ul>
    </div>
  );
}

function TaskRow({ job: { id, name, what }, task, refresh }: { job: Job; task: Task; refresh: () => Promise<void> }) {
  const { run, running, error } = useRun(task, refresh);
  const failed = task.state === 'error';
  const next = nextRun(task);

  return (
    <li className={cn('task-row', isRunning(task) && 'is-running')} id={`task-${id}`}>
      <span className={cn('task-icon', failed && 'is-failed')} aria-hidden="true">
        <Icon name={failed ? 'alert' : 'clock'} size={18} />
      </span>
      <div className="task-main">
        <a className="task-link" href={`/settings/tasks/${id}`}>
          <span className="task-name">{name}</span>
        </a>
        <p className="task-when">
          {lastRun(task)}
          {next && <span className="task-next"> {next}.</span>}
        </p>
        <JobProgress task={task} label={t('settings.tasks.progress_aria', { name })} />
        {error && <InlineError id={`task-run-err-${id}`}>{error}</InlineError>}
        <p className="sr-only">{what}</p>
      </div>
      {task.runnable && (
        <Button
          variant="icon"
          className="task-run"
          aria-label={t('settings.tasks.run_aria', { name })}
          title={running ? t('settings.tasks.running') : t('settings.tasks.run_now')}
          disabled={running}
          onClick={run}
        >
          {running ? <Spinner size={14} /> : <Icon name="play" size={14} />}
        </Button>
      )}
    </li>
  );
}

// ---------------------------------------------------------------- one job

function TaskPage({ id }: { id: string }) {
  const tasks = useTasks();
  const { name, what } = jobOf(id);
  useArrival(tasks.data !== undefined);

  return (
    <>
      <a className="back-link" href="/settings/tasks">
        <Icon name="chevronLeft" size={14} />
        {t('settings.tasks.all_tasks')}
      </a>
      <Card id={`task-${id}`} title={name} sub={what}>
        <DataView view={tasks} className="stack" skeleton={<SkeletonRows count={3} />}>
          {(data) => {
            const task = data.tasks.find((one) => one.id === id);
            return task ? (
              <TaskDetails name={name} task={task} zone={data.time_zone} refresh={tasks.refresh} />
            ) : (
              <NoSuchTask />
            );
          }}
        </DataView>
      </Card>
    </>
  );
}

const NoSuchTask = () => (
  <>
    <p className="fui-field__help">{t('settings.tasks.no_such_task')}</p>
    <Button href="/settings/tasks">{t('settings.tasks.all_tasks')}</Button>
  </>
);

interface TaskDetailsProps {
  name: string;
  task: Task;
  zone: Tasks['time_zone'];
  refresh: () => Promise<void>;
}

function TaskDetails({ name, task, zone, refresh }: TaskDetailsProps) {
  const { run, running, error } = useRun(task, refresh);
  const schedule = useSchedule(task, refresh);
  const mine = isAdmin() || !ADMIN_SCHEDULES.includes(task.id);

  const status = (
    <div className="task-status">
      <p className="task-when">
        {lastRun(task)}
        {!!task.finished_at && <span className="muted"> ({dateTime(task.finished_at)})</span>}
      </p>
      <JobProgress task={task} label={t('settings.tasks.progress_aria', { name })} />
      {task.state === 'error' && task.error && <InlineError id="task-err">{task.error}</InlineError>}
      {error && <InlineError id="task-run-err">{error}</InlineError>}
    </div>
  );
  if (!task.schedulable)
    return (
      <>
        {status}
        <NeedsFile id={task.id} />
      </>
    );

  const openAdd = () => openDialog((dialog) => <AddTrigger {...dialog} task={task} onAdd={schedule.add} />);
  return (
    <>
      {status}
      <div className="form-actions task-actions">
        {mine && (
          <Button variant="primary" onClick={openAdd}>
            <Icon name="plus" size={13} />
            {t('settings.tasks.add_trigger')}
          </Button>
        )}
        {task.runnable && (
          <Button disabled={running} onClick={run}>
            <Icon name="play" size={12} />
            {isRunning(task) ? t('settings.tasks.running') : t('settings.tasks.run_now')}
          </Button>
        )}
        {mine && task.custom && (
          <Button variant="ghost" busy={schedule.resetting && t('settings.tasks.resetting')} onClick={schedule.reset}>
            {t('settings.tasks.reset')}
          </Button>
        )}
      </div>
      <div className="fui-field">
        <div className="fui-field__label">{t('settings.tasks.runs')}</div>
        <TriggerList triggers={task.triggers} onRemove={mine ? schedule.remove : undefined} />
        {schedule.error && <InlineError id="trigger-err">{schedule.error}</InlineError>}
      </div>
      <p className="fui-field__help">
        {zoneWords(zone)} {!!task.next_at && t('settings.tasks.next_run', { when: dateTime(task.next_at) })}
      </p>
    </>
  );
}

function NeedsFile({ id }: { id: string }) {
  const { href, label } = startedFrom(id);
  return <p className="fui-field__help">{tNode('settings.tasks.needs_file', { where: <a href={href}>{label}</a> })}</p>;
}

const asText = (trigger: Trigger) => JSON.stringify(trigger);

/** Changes a job's triggers. The server takes the whole list, so each change is made to what the one before it left:
 *  two triggers removed before the first answer would otherwise both start from the list on screen, and the second would
 *  put the first one back. */
function useSchedule(task: Task, refresh: () => Promise<void>) {
  const inTurn = useInTurn();
  const left = useRef<Trigger[] | null>(null); // what the last change made of it, until the server's own is read
  const waiting = useRef(0);
  const [error, setError] = useState<string | null>(null);
  const [resetting, setResetting] = useState(false);
  const path = `/tasks/${encodeURIComponent(task.id)}/triggers`;

  async function change(request: (now: Trigger[]) => Promise<Trigger[] | null>) {
    waiting.current += 1;
    await inTurn(async () => {
      setError(null);
      try {
        left.current = await request(left.current ?? task.triggers);
      } catch (e) {
        setError((e as ApiError).message);
      }
      await refresh();
      waiting.current -= 1;
      if (!waiting.current) left.current = null;
    });
  }
  const save = (next: (now: Trigger[]) => Trigger[]) =>
    change(async (now) => {
      const triggers = next(now);
      await api.put(path, { triggers });
      return triggers;
    });

  return {
    error,
    resetting,
    add: (trigger: Trigger) => save((now) => [...now, trigger]),
    remove: (trigger: Trigger) => save((now) => now.filter((one) => asText(one) !== asText(trigger))),
    async reset() {
      setResetting(true);
      await change(async () => {
        await api.del(path);
        return null;
      });
      setResetting(false);
    },
  };
}

interface TriggerListProps {
  triggers: Trigger[];
  /** Nothing can be taken away without it. */
  onRemove?: (trigger: Trigger) => Promise<void>;
}

function TriggerList({ triggers, onRemove }: TriggerListProps) {
  if (!triggers.length) {
    return (
      <div id="task-triggers">
        <p className="fui-field__help">{t('settings.tasks.no_triggers')}</p>
      </div>
    );
  }
  return (
    <ul className="trigger-list" id="task-triggers">
      {triggers.map((trigger) => (
        <TriggerRow key={asText(trigger)} trigger={trigger} onRemove={onRemove} />
      ))}
    </ul>
  );
}

function TriggerRow({ trigger, onRemove }: { trigger: Trigger } & Pick<TriggerListProps, 'onRemove'>) {
  const [removing, setRemoving] = useState(false);
  const words = triggerWords(trigger);

  async function remove() {
    setRemoving(true);
    await onRemove?.(trigger);
    setRemoving(false); // still here, it could not be removed
  }

  return (
    <li className="trigger-row">
      <span className="trigger-what">{words}</span>
      {!!trigger.limit_s && (
        <span className="trigger-limit muted">
          {t('settings.tasks.stops_after', { time: limitWords(trigger.limit_s) })}
        </span>
      )}
      {onRemove && (
        <Button
          variant="icon"
          className="trigger-remove"
          aria-label={t('settings.tasks.remove_aria', { trigger: words })}
          title={t('settings.tasks.remove')}
          disabled={removing}
          onClick={remove}
        >
          <Icon name="minus" size={14} />
        </Button>
      )}
    </li>
  );
}

export const tasks: SettingsSection = {
  key: 'tasks',
  label: t('settings.sections.tasks.label'),
  sub: t('settings.sections.tasks.sub'),
  group: t('settings.groups.data'),
  icon: 'clock',
  visible: () => can('manage'),
  entries: JOBS.map(({ id, name, what }) => ({
    id: `task-${id}`,
    label: name,
    hint: `${what} ${t('settings.tasks.find_hint')}`,
  })),
  Section: TasksSection,
};
