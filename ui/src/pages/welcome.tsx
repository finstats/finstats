// The welcome: the first time somebody signs in on a browser, and at the end of setup, the same card asks what this
// browser reads FinStats in: the language, how dates and times are written, the colours and which layout. It is asked
// once a person (the server keeps that), and what it asks is the browser's own choice (Settings → Appearance). Skip
// keeps British English, 31/01/2026, 13:05, the device's colours and FinStats. Choosing a language speaks it at once, in
// place, so setup's steps above are not lost to a reload.

import { type ReactNode, type Ref, useEffect, useRef, useState } from 'react';
import { Logo } from '@/components/logo';
import { Button } from '@/components/ui/button';
import { ChoiceGroup } from '@/components/ui/choice';
import { Icon } from '@/components/ui/icon';
import { cn } from '@/finui/cn';
import { dateExample, setFormats, timeExample } from '@/lib/format';
import { useTitle } from '@/lib/hooks';
import { keepLanguage, lang, LANGUAGES, loadLanguage, t } from '@/lib/i18n';
import { ownPage, type PageProps } from '@/lib/router';
import { type Layout, markWelcomed, setLayoutChoice, setTheme, type Theme, theme } from '@/lib/state';
import { DATE_FORMATS, TIME_FORMATS } from '@/lib/when';

interface Choices { language: string; date: string; time: string; theme: Theme; layout: Layout }

/** What Skip keeps, and where the choices start: the United Kingdom's way, and FinStats. */
const DEFAULTS: Choices = { language: 'en-GB', date: 'dd/mm/yyyy', time: 'HH:mm', theme: 'device', layout: 'finstats' };

const startingChoices = (): Choices => ({
  ...DEFAULTS,
  language: LANGUAGES.some((l) => l.tag === lang()) ? lang() : DEFAULTS.language,
  theme: theme.get(),
});

/** Where to go once done: `next` if it is one of FinStats' own pages (and not this one), else home. */
function safeNext(next: string): string {
  const to = ownPage(next);
  return to.startsWith('/welcome') ? '/' : to;
}

/** `/welcome?next=…`. */
export function WelcomePage({ query }: PageProps) {
  useTitle(t('welcome.title'));
  return <WelcomeCard next={query.get('next') || '/'} />;
}

interface WelcomeCardProps {
  next?: string;
  /** Draws setup's two steps above, done. */
  setup?: boolean;
}

export function WelcomeCard({ next = '/', setup }: WelcomeCardProps) {
  const [chosen, setChosen] = useState(startingChoices);
  const [step, setStep] = useState(0);
  const [, setSpoken] = useState(lang);
  const choose = (choice: Partial<Choices>) => setChosen((was) => ({ ...was, ...choice }));

  // Each step opens on its first field.
  const body = useRef<HTMLLIElement>(null);
  useEffect(() => body.current?.querySelector<HTMLElement>('select, input')?.focus(), [step]);

  async function speak(language: string) {
    choose({ language });
    setSpoken(await loadLanguage(language));   // the card says itself again in it
  }

  async function finish({ language, date, time, theme, layout }: Choices) {
    keepLanguage(language);
    setFormats({ date, time }, false);
    setTheme(theme);
    // Before the page loads again, or the request goes with it. Should it fail, the next visit asks again.
    try { await markWelcomed(); } catch (e) { console.error(e); }
    setLayoutChoice(layout, safeNext(next));   // loads the page again, in the layout chosen
  }

  const steps = [
    { title: t('welcome.step_language'), body: <LanguageStep value={chosen.language} onChange={speak} /> },
    { title: t('welcome.step_formats'), body: <FormatsStep chosen={chosen} onChange={choose} /> },
    { title: t('welcome.step_theme'), body: <ThemeStep value={chosen.theme} onChange={(theme) => { choose({ theme }); setTheme(theme); }} /> },
    { title: t('welcome.step_layout'), body: <LayoutStep value={chosen.layout} onChange={(layout) => choose({ layout })} /> },
  ];
  const isLast = step === steps.length - 1;

  return (
    <div className="auth-card auth-card-wide welcome">
      <div className="auth-brand"><Logo size={34} /><span className="brand-name">FinStats</span></div>
      <h1 className="auth-title">{setup ? t('auth.setup.title') : t('welcome.title')}</h1>
      <p className="auth-sub">{t('welcome.sub')}</p>
      <ol className="wizard">
        {setup && <Step state="done" title={t('auth.setup.step_connect')} />}
        {setup && <Step state="done" title={t('auth.setup.step_sign_in')} />}
        {steps.map(({ title, body: fields }, i) => {
          if (i !== step) return <Step key={i} state={i < step ? 'done' : 'locked'} title={title} />;
          return (
            <Step key={i} ref={body} state="current" title={title}>
              {fields}
              <div className="form-actions welcome-actions">
                {step > 0 && <Button variant="ghost" onClick={() => setStep(step - 1)}>{t('welcome.back')}</Button>}
                <Button variant="primary" onClick={() => (isLast ? finish(chosen) : setStep(step + 1))}>
                  {isLast ? t('welcome.done') : t('welcome.next')}
                </Button>
              </div>
            </Step>
          );
        })}
      </ol>
      <div className="welcome-skip">
        <Button variant="ghost" size="sm" onClick={() => finish(DEFAULTS)}>{t('welcome.skip')}</Button>
        <span className="fui-field__help">{t('welcome.skip_note')}</span>
      </div>
    </div>
  );
}

interface StepProps {
  state: 'done' | 'current' | 'locked';
  title: string;
  children?: ReactNode;
  ref?: Ref<HTMLLIElement>;
}

function Step({ state, title, children, ref }: StepProps) {
  return (
    <li ref={ref} className={`wizard-step is-${state}`}>
      <h2 className="wizard-title">
        {title}
        {state === 'done' && <Icon name="check" size={14} />}
      </h2>
      {children}
    </li>
  );
}

// ---------------------------------------------------------------- the four questions

interface SelectFieldProps {
  id: string;
  label: string;
  value: string;
  onChange: (value: string) => void;
  children: ReactNode;
}

function SelectField({ id, label, value, onChange, children }: SelectFieldProps) {
  return (
    <div className="fui-field">
      <label className="fui-field__label" htmlFor={id}>{label}</label>
      <select className="fui-field__input" id={id} value={value} onChange={(e) => onChange(e.currentTarget.value)}>
        {children}
      </select>
    </div>
  );
}

function LanguageStep({ value, onChange }: { value: string; onChange: (tag: string) => void }) {
  return (
    <SelectField id="w-language" label={t('settings.appearance.language')} value={value} onChange={onChange}>
      {LANGUAGES.map(({ tag, name, checked }) => (
        <option key={tag} value={tag} lang={tag}>{checked ? name : `${name} · ${t('welcome.unchecked')}`}</option>
      ))}
    </SelectField>
  );
}

function FormatsStep({ chosen, onChange }: { chosen: Choices; onChange: (choice: Partial<Choices>) => void }) {
  return (
    <div className="auth-form">
      <SelectField id="w-date" label={t('settings.appearance.date_format')} value={chosen.date} onChange={(date) => onChange({ date })}>
        {DATE_FORMATS.map((format) => <option key={format} value={format}>{dateExample(format)}</option>)}
      </SelectField>
      <SelectField id="w-time" label={t('settings.appearance.time_format')} value={chosen.time} onChange={(time) => onChange({ time })}>
        {TIME_FORMATS.map((format) => <option key={format} value={format}>{timeExample(format)}</option>)}
      </SelectField>
    </div>
  );
}

/** Shown at once: the choice is the page's colours, so the card itself is the preview. */
function ThemeStep({ value, onChange }: { value: Theme; onChange: (theme: Theme) => void }) {
  return (
    <ChoiceGroup
      label={t('welcome.theme_label')}
      name="w-theme"
      value={value}
      options={[
        { value: 'light', label: t('theme.light'), help: t('welcome.theme_light') },
        { value: 'device', label: t('theme.device'), help: t('welcome.theme_device') },
        { value: 'dark', label: t('theme.dark'), help: t('welcome.theme_dark') },
      ]}
      onChange={onChange}
    />
  );
}

function LayoutStep({ value, onChange }: { value: Layout; onChange: (layout: Layout) => void }) {
  const layouts: { key: Layout; name: string; line: string }[] = [
    { key: 'finstats', name: 'FinStats', line: t('welcome.layout_finstats') },
    { key: 'simple', name: t('settings.appearance.layout_simple'), line: t('welcome.layout_simple') },
  ];
  return (
    <div className="welcome-layouts" role="radiogroup" aria-label={t('settings.appearance.layout')}>
      {layouts.map(({ key, name, line }) => (
        <label key={key} className={cn('welcome-layout', key === value && 'is-chosen')}>
          <input type="radio" name="w-layout" value={key} checked={key === value} onChange={() => onChange(key)} />
          <img src={`/assets/welcome/${key}.png`} alt="" width={480} height={300} loading="lazy" decoding="async" />
          <span className="welcome-layout__name">{name}</span>
          <span className="welcome-layout__line">{line}</span>
        </label>
      ))}
    </div>
  );
}
