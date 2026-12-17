// /setup (first run) and /login. Submit buttons stay enabled; we validate on submit, show errors next to the field, and
// only disable while a request runs.

import { type FormEvent, type ReactNode, useEffect, useRef, useState } from 'react';
import { flushSync } from 'react-dom';
import { Logo } from '@/components/logo';
import { Button } from '@/components/ui/button';
import { FormField, InlineError } from '@/components/ui/field';
import { Icon } from '@/components/ui/icon';
import { cn } from '@/finui/cn';
import { api, type ApiError, isAbort } from '@/lib/api';
import { useSignal, useTitle } from '@/lib/hooks';
import { t, tNode } from '@/lib/i18n';
import { navigate, ownPage, type PageProps } from '@/lib/router';
import { type Me, resetCaches, state } from '@/lib/state';
import { type Attempt, newCode, QuickConnect, quickConnectOffered, type SignedIn } from '@/pages/quickconnect';
import { WelcomeCard } from '@/pages/welcome';

interface AuthCardProps { title: string; sub: ReactNode; wide?: boolean; children: ReactNode }

function AuthCard({ title, sub, wide, children }: AuthCardProps) {
  return (
    <div className={cn('auth-card', wide && 'auth-card-wide')}>
      <div className="auth-brand"><Logo size={34} /><span className="brand-name">FinStats</span></div>
      <h1 className="auth-title">{title}</h1>
      <p className="auth-sub">{sub}</p>
      {children}
    </div>
  );
}

/** What was typed is wrong: it is selected, to be typed over. */
function typeAgain(input: HTMLInputElement | null) {
  input?.select();
  input?.focus();
}

// ---------------------------------------------------------------- /setup

/** A Jellyfin that answered at `url`. */
interface Tested { url: string; server_name?: string; version?: string }
interface SetupErrors { code?: string; url?: string; username?: string; password?: string; form?: string }

function normalizeUrl(raw: string): { url: string; error?: undefined } | { error: string; url?: undefined } {
  let url = raw.trim();
  if (!url) return { error: t('auth.setup.address_empty') };
  if (!/^https?:\/\//i.test(url)) url = 'http://' + url;
  // Chrome escapes a space in a host rather than refusing it, so a host it had to escape is not one.
  const host = URL.canParse(url) ? new URL(url).hostname : '';
  if (!host || /[\s%]/.test(host)) return { error: t('auth.setup.address_invalid') };
  return { url: url.replace(/\/+$/, '') };
}

/** The server's own words as one sentence, finished. */
const sentence = (words: string) => (/[.!?]$/.test(words) ? words : `${words}.`);

/** What the two steps share: the first one's answers, which the second sends too, and what is wrong with any of them. */
function useSetup() {
  const [code, setCode] = useState('');
  const [address, setAddress] = useState('');
  const [tested, setTested] = useState<Tested | null>(null);
  const [errors, setErrors] = useState<SetupErrors>({});
  const codeInput = useRef<HTMLInputElement>(null);
  const addressInput = useRef<HTMLInputElement>(null);

  const wrong = (error: SetupErrors) => setErrors((was) => ({ ...was, ...error }));
  return {
    code, setCode, codeInput, address, setAddress, addressInput, tested, setTested, errors, wrong,
    wrongCode(error: string) {
      wrong({ code: error });
      typeAgain(codeInput.current);
    },
    wrongAddress(error: string) {
      wrong({ url: error });
      addressInput.current?.focus();
    },
  };
}
type Setup = ReturnType<typeof useSetup>;

export function SetupPage() {
  useTitle(t('auth.setup.page_title'));
  const setup = useSetup();
  const [done, setDone] = useState(false);
  const { tested, codeInput } = setup;
  useEffect(() => codeInput.current!.focus(), []);

  function finish(user: Me) {
    state.user = user;
    // The same card goes on with the welcome's questions, setup's two steps shown done above them.
    history.replaceState(history.state, '', '/welcome');
    setDone(true);
  }
  if (done) return <WelcomeCard setup />;

  return (
    <AuthCard wide title={t('auth.setup.title')} sub={t('auth.setup.sub')}>
      <ol className="wizard">
        <li className={cn('wizard-step', !tested && 'is-current')}>
          <h2 className="wizard-title">{t('auth.setup.step_connect')}</h2>
          <ConnectForm setup={setup} />
        </li>
        <li className={cn('wizard-step', !tested && 'is-locked')}>
          <h2 className="wizard-title">{t('auth.setup.step_sign_in')}</h2>
          <p className="fui-field__help wizard-locked-note">{t('auth.setup.test_first')}</p>
          <AdminForm setup={setup} onFinish={finish} />
        </li>
      </ol>
    </AuthCard>
  );
}

/** The first step: where Jellyfin is, and the one-time code FinStats wrote to its log. Until setup is done, whoever
 *  reaches the port could otherwise run it. */
function ConnectForm({ setup }: { setup: Setup }) {
  const { code, setCode, codeInput, address, setAddress, addressInput, tested, setTested, errors, wrong, wrongCode, wrongAddress } = setup;
  const [testing, setTesting] = useState(false);

  async function submit(e: FormEvent) {
    e.preventDefault();
    const said = code.trim();
    if (!said) { wrongCode(t('auth.setup.code_empty')); return; }
    wrong({ code: undefined });
    const { url, error } = normalizeUrl(address);
    if (error !== undefined) { wrongAddress(error); return; }
    wrong({ url: undefined });
    setAddress(url);
    setTesting(true);
    try {
      const info = await api.post('/setup/test', { url, code: said }, { quiet401: true });
      setTested({ url, ...info });
    } catch (error) {
      const { status, message } = error as ApiError;
      setTested(null);
      if (status === 409) {
        // Somebody has set it up meanwhile.
        state.status = await api.get('/status');
        navigate('/login', { replace: true });
      } else if (status === 428) wrongCode(t('auth.setup.code_wrong'));
      // A refusal of the address itself is not a failed connection.
      else wrongAddress(status === 400 ? sentence(message) : t('auth.setup.couldnt_connect', { reason: sentence(message) }));
    } finally {
      setTesting(false);
    }
  }

  return (
    <form className="auth-form" noValidate onSubmit={submit}>
      <FormField
        ref={codeInput}
        id="setup-code"
        label={t('auth.setup.code')}
        placeholder="XXXX-XXXX"
        autoComplete="off"
        help={t('auth.setup.code_help')}
        error={errors.code}
        value={code}
        onChange={(e) => setCode(e.currentTarget.value)}
      />
      <FormField
        ref={addressInput}
        id="jf-url"
        label={t('auth.setup.address')}
        placeholder="http://jellyfin:8096"
        inputMode="url"
        autoComplete="url"
        help={t('auth.setup.address_help')}
        error={errors.url}
        value={address}
        onChange={(e) => {
          setAddress(e.currentTarget.value);
          setTested(null);   // what answered was at another address
        }}
      />
      <div className="form-actions">
        <Button variant="primary" type="submit" busy={testing && t('auth.setup.testing')}>{t('auth.setup.test')}</Button>
      </div>
      <div aria-live="polite">{tested && <Connected server={tested} />}</div>
    </form>
  );
}

function Connected({ server: { server_name, version } }: { server: Tested }) {
  return (
    <p className="fui-badge--status fui-badge--good test-ok">
      <Icon name="check" size={14} />
      <span>
        {tNode('auth.setup.connected', { server: <strong>{server_name || 'Jellyfin'}</strong> })}
        {version && <span className="mono">{` · Jellyfin ${version}`}</span>}
      </span>
    </p>
  );
}

/** The second step, once Jellyfin has answered: one of its administrators signs in. */
function AdminForm({ setup, onFinish }: { setup: Setup; onFinish: (user: Me) => void }) {
  const { code, tested, errors, wrong, wrongCode, wrongAddress } = setup;
  const [username, setUsername] = useState('');
  const [password, setPassword] = useState('');
  const [finishing, setFinishing] = useState(false);
  const usernameInput = useRef<HTMLInputElement>(null);
  const passwordInput = useRef<HTMLInputElement>(null);

  useEffect(() => { if (tested) usernameInput.current!.focus(); }, [tested]);

  async function submit(e: FormEvent) {
    e.preventDefault();
    const name = username.trim();
    wrong({ form: undefined, username: name ? undefined : t('auth.login.username_empty') });
    if (!name) { usernameInput.current!.focus(); return; }
    if (!tested) { wrongAddress(t('auth.setup.test_first')); return; }
    setFinishing(true);
    try {
      const { user } = await api.post('/setup', { url: tested.url, username: name, password, code: code.trim() }, { quiet401: true });
      try {
        state.status = await api.get('/status');
      } catch {
        state.status = { ...state.status!, configured: true, server_name: tested.server_name };
      }
      onFinish(user);
    } catch (error) {
      setFinishing(false);
      const { status, message } = error as ApiError;
      if (status === 428) wrongCode(t('auth.setup.code_wrong'));
      else if (status === 401) {
        wrong({ password: t('auth.login.wrong') });
        typeAgain(passwordInput.current);
      } else if (status === 403) {
        wrong({ username: t('auth.setup.not_admin') });
        usernameInput.current?.focus();
      } else wrong({ form: message });
    }
  }

  return (
    <form className="auth-form" noValidate hidden={!tested} onSubmit={submit}>
      <FormField
        ref={usernameInput}
        id="username"
        label={t('auth.setup.admin_username')}
        autoComplete="username"
        error={errors.username}
        value={username}
        onChange={(e) => setUsername(e.currentTarget.value)}
      />
      <FormField
        ref={passwordInput}
        id="password"
        type="password"
        label={t('auth.login.password')}
        autoComplete="current-password"
        error={errors.password}
        value={password}
        onChange={(e) => setPassword(e.currentTarget.value)}
      />
      <p className="fui-field__help"><Icon name="shield" size={13} /> {t('auth.setup.password_note')}</p>
      <div className="form-actions">
        <Button variant="primary" type="submit" busy={finishing && t('auth.setup.finishing')}>{t('auth.setup.finish')}</Button>
      </div>
      <div>{errors.form && <InlineError id="setup-err">{errors.form}</InlineError>}</div>
    </form>
  );
}

// ---------------------------------------------------------------- /login

interface LoginErrors { username?: string; password?: string; form?: string }

/** What is wrong when signing in is refused. */
function refusal({ status, message }: ApiError): LoginErrors {
  if (status === 401) return { password: t('auth.login.wrong') };
  if (status === 403) return { form: t('auth.login.admins_only') };
  if (status === 429) return { form: t('auth.login.too_many') };
  return { form: message };
}

export function LoginPage({ query }: PageProps) {
  useTitle(t('auth.login.title'));
  const signal = useSignal();
  const [username, setUsername] = useState('');
  const [password, setPassword] = useState('');
  const [errors, setErrors] = useState<LoginErrors>({});
  const [busy, setBusy] = useState<'password' | 'quick' | null>(null);
  const [offered, setOffered] = useState(false);
  const [quick, setQuick] = useState<Attempt | null>(null);
  const usernameInput = useRef<HTMLInputElement>(null);
  const passwordInput = useRef<HTMLInputElement>(null);
  const quickButton = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    usernameInput.current!.focus();
    // Offered once Jellyfin has said it has it; the password form never waits for that.
    void quickConnectOffered(signal).then(setOffered);
  }, []);

  /** Signed in, whichever way: on to where they were going. */
  function enter({ user }: SignedIn) {
    state.user = user;
    resetCaches();
    navigate(ownPage(query.get('next')), { replace: true });
  }

  async function signIn(e: FormEvent) {
    e.preventDefault();
    const name = username.trim();
    setErrors({ username: name ? undefined : t('auth.login.username_empty') });
    if (!name) { usernameInput.current!.focus(); return; }
    setBusy('password');
    try {
      enter(await api.post('/auth/login', { username: name, password }, { quiet401: true }));
    } catch (error) {
      const refused = refusal(error as ApiError);
      setBusy(null);
      setErrors(refused);
      if (refused.password) typeAgain(passwordInput.current);
    }
  }

  async function startQuickConnect() {
    setErrors({ ...errors, form: undefined });
    setBusy('quick');
    try {
      setQuick(await newCode(signal));
    } catch (error) {
      if (isAbort(error)) return;
      const { status, message } = error as ApiError;
      setErrors({ ...errors, form: message });
      if (status === 409) setOffered(false);   // switched off since it was offered
    } finally {
      setBusy(null);
    }
  }

  function backToPassword() {
    flushSync(() => setQuick(null));
    quickButton.current!.focus();
  }

  const server = state.status?.server_name;
  return (
    <AuthCard
      title={t('auth.login.title')}
      sub={server ? tNode('auth.login.sub_on', { server: <strong>{server}</strong> }) : t('auth.login.sub')}
    >
      <div>
        {quick ? <QuickConnect first={quick} signal={signal} onSignedIn={enter} onBack={backToPassword} /> : (
          <form className="auth-form" noValidate onSubmit={signIn}>
            <FormField
              ref={usernameInput}
              id="username"
              label={t('auth.login.username')}
              autoComplete="username"
              error={errors.username}
              value={username}
              onChange={(e) => setUsername(e.currentTarget.value)}
            />
            <FormField
              ref={passwordInput}
              id="password"
              type="password"
              label={t('auth.login.password')}
              autoComplete="current-password"
              error={errors.password}
              value={password}
              onChange={(e) => setPassword(e.currentTarget.value)}
            />
            <div>{errors.form && <InlineError id="login-err">{errors.form}</InlineError>}</div>
            <Button variant="primary" block type="submit" busy={busy === 'password' && t('auth.login.signing_in')}>
              {t('auth.login.sign_in')}
            </Button>
            <Button ref={quickButton} block hidden={!offered} busy={busy === 'quick' && t('auth.login.quick.starting')} onClick={startQuickConnect}>
              {t('auth.login.quick.use')}
            </Button>
          </form>
        )}
      </div>
    </AuthCard>
  );
}
