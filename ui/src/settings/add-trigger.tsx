// Jellyfin's "Add trigger" dialog: a type, what that type needs, and a time limit where a run can be stopped.

import { type FormEvent, useRef, useState } from 'react';
import { Button } from '@/components/ui/button';
import { Modal } from '@/components/ui/modal';
import type { DialogProps } from '@/lib/dialogs';
import { lang, t } from '@/lib/i18n';
import { Field, Problem, type Task, type Trigger } from './common';
import { amount, DAYS, INTERVALS, sameTrigger, timeWords } from './task-words';

const QUARTERS = Array.from({ length: 96 }, (_, i) => i * 15);
const THREE_AT_NIGHT = 180,
  AN_HOUR = 3600,
  MOST_HOURS = 168;
const capital = (word: string) => word[0]!.toLocaleUpperCase(lang()) + word.slice(1);

interface AddTriggerProps extends DialogProps {
  task: Task;
  onAdd: (trigger: Trigger) => void;
}

export function AddTrigger({ open, onClose, task, onAdd }: AddTriggerProps) {
  const first = useRef<HTMLSelectElement>(null);
  const limitInput = useRef<HTMLInputElement>(null);
  const [type, setType] = useState('daily');
  const [day, setDay] = useState(0);
  const [time, setTime] = useState(THREE_AT_NIGHT);
  const [every, setEvery] = useState(AN_HOUR);
  const [error, setError] = useState<{ id: string; text: string } | null>(null);
  const timed = type === 'daily' || type === 'weekly';

  function submit(e: FormEvent) {
    e.preventDefault();
    const trigger: Trigger = { type };
    if (timed) trigger.at_min = time;
    if (type === 'weekly') trigger.day = day;
    if (type === 'interval') trigger.every_s = every;

    const limit = limitInput.current?.value.trim();
    if (limit) {
      const hours = Number(limit);
      if (!(hours > 0 && hours <= MOST_HOURS)) {
        setError({ id: 'trigger-limit-err', text: t('settings.tasks.dialog.limit_range') });
        limitInput.current!.focus();
        return;
      }
      trigger.limit_s = Math.round(hours * AN_HOUR);
    }
    if (task.triggers.some((one) => sameTrigger(one, trigger))) {
      setError({ id: 'trigger-dup-err', text: t('settings.tasks.dialog.duplicate') });
      return;
    }
    onClose();
    onAdd(trigger);
  }

  return (
    <Modal open={open} onClose={onClose} title={t('settings.tasks.add_trigger')} initialFocus={first}>
      <form className="stack trigger-form" noValidate onSubmit={submit}>
        <Field id="trigger-type" label={t('settings.tasks.dialog.type')}>
          <select
            ref={first}
            className="fui-field__input"
            id="trigger-type"
            value={type}
            onChange={(e) => setType(e.currentTarget.value)}
          >
            <option value="daily">{t('settings.tasks.dialog.daily')}</option>
            <option value="weekly">{t('settings.tasks.dialog.weekly')}</option>
            <option value="interval">{t('settings.tasks.dialog.interval')}</option>
            <option value="startup">{t('settings.tasks.trigger.startup')}</option>
            {task.can.after_scan && <option value="after_scan">{t('settings.tasks.trigger.after_scan')}</option>}
          </select>
        </Field>
        <Field id="trigger-day" label={t('settings.tasks.dialog.day')} hidden={type !== 'weekly'}>
          <select
            className="fui-field__input"
            id="trigger-day"
            value={day}
            onChange={(e) => setDay(Number(e.currentTarget.value))}
          >
            {DAYS.map((name, i) => (
              <option key={i} value={i}>
                {capital(name)}
              </option>
            ))}
          </select>
        </Field>
        <Field id="trigger-time" label={t('settings.tasks.dialog.time')} hidden={!timed}>
          <select
            className="fui-field__input"
            id="trigger-time"
            value={time}
            onChange={(e) => setTime(Number(e.currentTarget.value))}
          >
            {QUARTERS.map((minute) => (
              <option key={minute} value={minute}>
                {timeWords(minute)}
              </option>
            ))}
          </select>
        </Field>
        <Field id="trigger-every" label={t('settings.tasks.dialog.every')} hidden={type !== 'interval'}>
          <select
            className="fui-field__input"
            id="trigger-every"
            value={every}
            onChange={(e) => setEvery(Number(e.currentTarget.value))}
          >
            {INTERVALS.map((seconds) => (
              <option key={seconds} value={seconds}>
                {amount(seconds)}
              </option>
            ))}
          </select>
        </Field>
        {task.can.limit && (
          <Field
            id="trigger-limit"
            label={t('settings.tasks.dialog.limit')}
            help={t('settings.tasks.dialog.limit_help')}
          >
            <input
              ref={limitInput}
              className="fui-field__input fui-field__input--num mono"
              id="trigger-limit"
              type="number"
              min="0.25"
              max={MOST_HOURS}
              step="0.25"
              inputMode="decimal"
              aria-describedby="trigger-limit-help"
            />
          </Field>
        )}
        <Problem id={error?.id ?? 'trigger-err'}>{error?.text}</Problem>
        <div className="form-actions">
          <Button variant="ghost" onClick={onClose}>
            {t('common.cancel')}
          </Button>
          <Button variant="primary" type="submit">
            {t('settings.tasks.dialog.add')}
          </Button>
        </div>
      </form>
    </Modal>
  );
}
