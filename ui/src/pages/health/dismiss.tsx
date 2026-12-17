// Setting a finding aside: Library health's and Capacity's alike, one dismissal for both.

import { type FormEvent, type ReactNode, useRef, useState } from 'react';
import { Button } from '@/components/ui/button';
import { InlineError } from '@/components/ui/field';
import { Icon } from '@/components/ui/icon';
import { Modal } from '@/components/ui/modal';
import { WriteButton } from '@/components/write-button';
import { api } from '@/lib/api';
import { type DialogProps, openDialog } from '@/lib/dialogs';
import { t } from '@/lib/i18n';
import type { Dismissible } from './finding';

interface Asking {
  finding: Dismissible;
  /** What was found, in a sentence. */
  line: string;
  /** Draws the page again once it is set aside. */
  onDone: () => unknown;
}

/** Asks for a note, then sets the finding aside. */
export const askDismiss = (asking: Asking) => openDialog((dialog) => <DismissDialog {...dialog} {...asking} />);

function DismissDialog({ open, onClose, finding, line, onDone }: DialogProps & Asking) {
  const field = useRef<HTMLInputElement>(null);
  const [note, setNote] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');

  async function dismiss(event: FormEvent) {
    event.preventDefault();
    setBusy(true);
    try {
      await api.post('/library/health/dismiss', { key: finding.key, note });
      onClose();
      onDone();
    } catch (refused) {
      setBusy(false);
      setError((refused as Error).message);
    }
  }

  return (
    <Modal open={open} onClose={onClose} title={t('pages.health.dismiss.title')} initialFocus={field}>
      <form className="stack-sm" onSubmit={dismiss}>
        <p className="fui-field__help">{`${finding.title}: ${line}.`}</p>
        <div className="fui-field">
          <label className="fui-field__label" htmlFor="health-note">{t('pages.health.dismiss.note')}</label>
          <input
            ref={field}
            id="health-note"
            className="fui-field__input"
            type="text"
            maxLength={500}
            autoComplete="off"
            placeholder={t('pages.health.dismiss.note_placeholder')}
            value={note}
            onChange={(event) => setNote(event.currentTarget.value)}
          />
        </div>
        <p className="fui-field__help">
          {finding.key.startsWith('capacity:')
            ? t('pages.health.dismiss.comes_back_capacity')
            : t('pages.health.dismiss.comes_back')}
        </p>
        {error && <InlineError id="health-error">{error}</InlineError>}
        <div className="form-actions">
          <Button variant="primary" type="submit" busy={busy && t('pages.health.dismiss.dismissing')}>
            <Icon name="check" size={14} />
            {t('pages.health.dismiss.dismiss')}
          </Button>
          <Button variant="ghost" onClick={onClose}>{t('common.cancel')}</Button>
        </div>
      </form>
    </Modal>
  );
}

interface BringBackButtonProps {
  finding: Dismissible;
  onDone: () => unknown;
  busyLabel: string;
  refusal: (error: string) => string;
  children: ReactNode;
}

/** Puts a finding back among the others. */
export function BringBackButton({ finding, children, ...button }: BringBackButtonProps) {
  return (
    <WriteButton {...button} write={() => api.post('/library/health/undismiss', { key: finding.key })}>
      <Icon name="refresh" size={13} />
      {children}
    </WriteButton>
  );
}

/** Says that it was set aside, and the note somebody left with it. */
export function SetAside({ note, children }: { note?: string | null; children: ReactNode }) {
  return (
    <p className="health-aside">
      <Icon name="check" size={12} />
      {children}
      {note && `: ${note}`}
    </p>
  );
}
