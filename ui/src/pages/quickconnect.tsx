// Signing in with a code instead of a password (Jellyfin's Quick Connect): the code, how to use it, and a question every
// two seconds about whether somebody has approved it. Jellyfin's own secret never comes here; `id` is FinStats'.

import { type Ref, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { Button } from '@/components/ui/button';
import { CopyButton } from '@/components/ui/copy';
import { Spinner } from '@/components/ui/spinner';
import { cn } from '@/finui/cn';
import { api, type ApiError, isAbort } from '@/lib/api';
import { useLatest } from '@/lib/hooks';
import { t } from '@/lib/i18n';
import type { Me } from '@/lib/state';

const ASK_MS = 2000;

export interface Attempt { id: string; code: string }
/** What a password's sign-in answers too. */
export interface SignedIn { user: Me }

/** Whether Jellyfin offers it. Not knowing is no. */
export const quickConnectOffered = (signal: AbortSignal): Promise<boolean> =>
  api.get('/auth/quick-connect', null, { signal, quiet401: true }).then((r) => r.enabled === true, () => false);

/** A new code. The server holds one for each browser: asking again ends the one before. */
export const newCode = (signal: AbortSignal): Promise<Attempt> =>
  api.post('/auth/quick-connect', undefined, { signal, quiet401: true });

const pathOf = (attempt: Attempt) => `/auth/quick-connect/${encodeURIComponent(attempt.id)}`;

/** Why a code is no longer good, and whether another can be asked for. */
interface Ended { text: string; renew: boolean }
/** 409: Quick Connect has been switched off in Jellyfin, so there are no more codes to have. */
const endedBy = (e: ApiError, text = e.message): Ended => ({ text, renew: e.status !== 409 });

interface QuickConnectProps {
  first: Attempt;
  /** The sign-in page's: a question on its way is worth its answer for as long as that page is open. */
  signal: AbortSignal;
  /** Somebody approved it. */
  onSignedIn: (answer: SignedIn) => void;
  /** They would rather type a password. */
  onBack: () => void;
}

export function QuickConnect({ first, signal, onSignedIn, onBack }: QuickConnectProps) {
  const [attempt, setAttempt] = useState(first);
  const [ended, setEnded] = useState<Ended | null>(null);
  const [unreachable, setUnreachable] = useState(false);
  const [renewing, setRenewing] = useState(false);
  const code = useRef<HTMLDivElement>(null);
  const again = useRef<HTMLButtonElement>(null);

  useEffect(() => code.current!.focus(), [attempt]);
  useEffect(() => { if (ended?.renew) again.current!.focus(); }, [ended]);

  const signedIn = useLatest(onSignedIn);
  useLayoutEffect(() => {
    if (ended) return;
    let timer: ReturnType<typeof setTimeout>;
    let asking = false, over = false;

    async function ask() {
      if (asking || over) return;
      asking = true;
      clearTimeout(timer);
      try {
        const answer = await api.post(pathOf(attempt), undefined, { signal, quiet401: true });
        // Signed in, even if the page was just turned back to the password: the browser holds the session now.
        if (answer.user) { over = true; signedIn.current(answer); return; }
        if (!over) setUnreachable(false);
      } catch (error) {
        if (isAbort(error) || over) return;
        const e = error as ApiError;
        // Jellyfin or FinStats out of reach for a moment: the code is still good, so the question is asked again.
        if (e.status === 0 || e.status >= 500) setUnreachable(true);
        else setEnded(endedBy(e, e.status === 404 ? t('auth.login.quick.expired') : e.message));
      } finally {
        asking = false;
        later();
      }
    }
    function later() {
      clearTimeout(timer);
      if (!over && !signal.aborted) timer = setTimeout(ask, ASK_MS);
    }
    // On a phone the code is approved in another app, and a page behind one is not run: it asks as soon as it is back.
    const shownAgain = () => { if (!document.hidden) void ask(); };

    later();
    document.addEventListener('visibilitychange', shownAgain);
    return () => {
      over = true;
      clearTimeout(timer);
      document.removeEventListener('visibilitychange', shownAgain);
    };
  }, [attempt, ended]);

  async function renew() {
    setRenewing(true);
    try {
      setAttempt(await newCode(signal));
      setUnreachable(false);
      setEnded(null);
    } catch (e) {
      if (!isAbort(e)) setEnded(endedBy(e as ApiError));
    } finally {
      setRenewing(false);
    }
  }

  function leave() {
    // Not waited for: a code nobody gives up ends by itself.
    if (!ended) api.del(pathOf(attempt), { quiet401: true }).catch(() => {});
    onBack();
  }

  return (
    <div className="quick">
      <p id="quick-how">{t('auth.login.quick.how')}</p>
      <div>
        <div className={cn('quick-box', ended && 'is-over')}>
          <Code ref={code}>{attempt.code}</Code>
          <CopyButton text={attempt.code} label={t('auth.login.quick.copy')} />
        </div>
      </div>
      <p className="quick-said" role="status">
        {!ended && <Spinner />}
        <span>{ended?.text ?? (unreachable ? t('auth.login.quick.unreachable') : t('auth.login.quick.waiting'))}</span>
      </p>
      <Button ref={again} variant="primary" block hidden={!ended?.renew} busy={renewing && t('auth.login.quick.starting')} onClick={renew}>
        {t('auth.login.quick.new_code')}
      </Button>
      <Button variant="ghost" block onClick={leave}>{t('auth.login.quick.password')}</Button>
    </div>
  );
}

/** The code in two halves, and read out a character at a time, not as a hundred thousand and something. */
function Code({ children: code, ref }: { children: string; ref: Ref<HTMLDivElement> }) {
  const half = Math.ceil(code.length / 2);
  return (
    <div
      ref={ref}
      className="quick-code"
      role="img"
      tabIndex={-1}
      aria-label={`${t('auth.login.quick.code')}: ${[...code].join(' ')}`}
      aria-describedby="quick-how"
    >
      <span>{code.slice(0, half)}</span>
      <span>{code.slice(half)}</span>
    </div>
  );
}
