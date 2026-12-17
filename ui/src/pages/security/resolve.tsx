import { type FormEvent, useRef, useState } from 'react';
import { Button } from '@/components/ui/button';
import { InlineError } from '@/components/ui/field';
import { Icon } from '@/components/ui/icon';
import { Modal } from '@/components/ui/modal';
import { api } from '@/lib/api';
import { type DialogProps, openDialog } from '@/lib/dialogs';
import { t } from '@/lib/i18n';
import { type Alert, countryOf, journeyOf, travelText } from '@/pages/security/overview';

/** Asks what it was, then resolves the alert. `onDone` draws the page again. */
export const askResolve = (alert: Alert, onDone: () => unknown) =>
  openDialog((dialog) => <ResolveDialog {...dialog} alert={alert} onDone={onDone} />);

function ResolveDialog({ open, onClose, alert, onDone }: DialogProps & { alert: Alert; onDone: () => unknown }) {
  const field = useRef<HTMLInputElement>(null);
  const [note, setNote] = useState('');
  const [mute, setMute] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const journey = journeyOf(alert);
  const user = alert.user_name;

  async function resolve(event: FormEvent) {
    event.preventDefault();
    setBusy(true);
    try {
      await api.post(`/security/alerts/${alert.id}/resolve`, { note, mute });
      onClose();
      onDone();
    } catch (refused) {
      setBusy(false);
      setError((refused as Error).message);
    }
  }

  return (
    <Modal open={open} onClose={onClose} title={t('pages.security.resolve_title')} initialFocus={field}>
      <form className="stack-sm" onSubmit={resolve}>
        <p className="fui-field__help">
          {journey
            ? t('pages.security.resolve_help_travel', { user, travel: travelText(journey) })
            : t('pages.security.resolve_help_country', { user, country: countryOf(alert.details) })}
        </p>
        <div className="fui-field">
          <label className="fui-field__label" htmlFor="alert-note">{t('pages.security.note_label')}</label>
          <input
            ref={field}
            id="alert-note"
            className="fui-field__input"
            type="text"
            maxLength={500}
            autoComplete="off"
            placeholder={t('pages.security.note_placeholder')}
            value={note}
            onChange={(event) => setNote(event.currentTarget.value)}
          />
        </div>
        {journey && (
          <label className="fui-field__check">
            <input type="checkbox" checked={mute} onChange={(event) => setMute(event.currentTarget.checked)} />
            {t('pages.security.mute_pair', { from: journey.from.place, to: journey.to.place, user })}
          </label>
        )}
        {error && <InlineError id="alert-error">{error}</InlineError>}
        <div className="form-actions">
          <Button variant="primary" type="submit" busy={busy && t('pages.security.resolving')}>
            <Icon name="check" size={14} />
            {t('pages.security.resolve')}
          </Button>
          <Button variant="ghost" onClick={onClose}>{t('common.cancel')}</Button>
        </div>
      </form>
    </Modal>
  );
}
