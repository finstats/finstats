// Settings → Appearance: how FinStats looks to you, and to nobody else. All but the last of it is this browser's alone
// (lib/state.ts, lib/format.ts, lib/i18n.tsx): the language, the formats, the layout, and the menu it has at this width.
// The last is a FinUI preset, the code FinUI create makes (finui.finstats.no/create), which your account keeps.

import { type KeyboardEvent, type ReactNode, useRef, useState, useSyncExternalStore } from 'react';
import { Button } from '@/components/ui/button';
import { STYLES as DESKTOP_STYLES, sideOf, styleOf as desktopStyleOf } from '@/components/ui/desktop-nav.plan';
import { Fact, Facts } from '@/components/ui/facts';
import { Icon } from '@/components/ui/icon';
import { STYLES as MOBILE_STYLES, styleOf as mobileStyleOf } from '@/components/ui/mobile-nav.plan';
import { SettingRow } from '@/components/ui/setting-row';
import { api } from '@/lib/api';
import { useData } from '@/lib/data';
import { dateExample, dateFormatChoice, setFormats, timeExample, timeFormatChoice } from '@/lib/format';
import { lang, LANGUAGES, setLanguage, storedLanguage, t, tOr } from '@/lib/i18n';
import {
  desktopNav,
  type Layout,
  layoutChoice,
  mobileNav,
  searchMode,
  type SearchMode,
  setDesktopNav,
  setLayoutChoice,
  setMobileNav,
  setSearchMode,
} from '@/lib/state';
import { useShared } from '@/lib/store';
import { DATE_FORMATS, TIME_FORMATS } from '@/lib/when';
import { Problem, SavedNote, SettingsCard, type SettingsSection, SwitchRow, useSave } from './common';

/** Where the mobile menu is in use: app.css' own width for it. Each menu is offered only at the width it is for. */
const phone = matchMedia('(max-width: 820px)');
const watchPhone = (changed: () => void) => {
  phone.addEventListener('change', changed);
  return () => phone.removeEventListener('change', changed);
};
const usePhone = () => useSyncExternalStore(watchPhone, () => phone.matches);

/** Simple mode has no menu, no search of FinStats' kind and a look of its own: only its layout is chosen there. */
const isSimple = () => layoutChoice() === 'simple';

/** What FinUI create offers: the axes of a preset, each with its options. A code has a digit for each axis. */
interface Presets {
  axes: { key: string; label: string; options: { key: string; label: string }[] }[];
}
interface Look {
  presets: Presets;
  code: string;
}

function AppearanceSection() {
  const look = useData<Look>(async (signal) => {
    const [mine, presets] = await Promise.all([
      api.get('/me/appearance', null, { signal }),
      fetch('/assets/finui/create/presets.json', { signal }).then((answer) => answer.json()),
    ]);
    return { presets, code: mine.finui_preset || '' };
  });

  return (
    <SettingsCard
      view={look}
      id="appearance"
      title={t('settings.sections.appearance.label')}
      sub={t('settings.appearance.card_sub')}
    >
      {({ presets, code }) => (
        <>
          <div className="fui-setting-row__rows">
            <LanguageRow />
            <FormatRow
              id="date_format"
              label={t('settings.appearance.date_format')}
              help={t('settings.appearance.date_format_help')}
              formats={DATE_FORMATS}
              example={dateExample}
              value={dateFormatChoice()}
              onChange={(date) => setFormats({ date })}
            />
            <FormatRow
              id="time_format"
              label={t('settings.appearance.time_format')}
              help={t('settings.appearance.time_format_help')}
              formats={TIME_FORMATS}
              example={timeExample}
              value={timeFormatChoice()}
              onChange={(time) => setFormats({ time })}
            />
            <LayoutRow />
            <MenuRows />
            {!isSimple() && <PresetRow code={code} onSaved={(saved) => look.show({ presets, code: saved })} />}
          </div>
          {!isSimple() && <PresetMeaning presets={presets} code={code} />}
        </>
      )}
    </SettingsCard>
  );
}

// ---------------------------------------------------------------- what this browser chose

interface SelectRowProps {
  /** The setting's; its select is `f-<id>`. */
  id: string;
  label: string;
  help: string;
  value: string;
  onChange: (value: string) => void;
  /** Says "Saved" when chosen. Without it the page is read again, which says enough. */
  confirms?: boolean;
  hidden?: boolean;
  /** Its options. */
  children: ReactNode;
}

/** A choice kept by this browser the moment it is made. */
function SelectRow({ id, label, help, value, onChange, confirms, hidden, children }: SelectRowProps) {
  const saving = useSave();
  const select = (
    <select
      className="fui-field__input"
      id={`f-${id}`}
      aria-describedby={`${id}-help`}
      value={value}
      onChange={(e) => {
        onChange(e.currentTarget.value);
        if (confirms) void saving.run(async () => {});
      }}
    >
      {children}
    </select>
  );
  return (
    <SettingRow id={id} label={label} labelFor={`f-${id}`} help={help} hidden={hidden}>
      {confirms ? (
        <div className="fui-field__row">
          <SavedNote saved={saving.saved} />
          {select}
        </div>
      ) : (
        select
      )}
    </SettingRow>
  );
}

/** The owner reads English and Norwegian and has checked those; the rest are translations nobody here can check, and the
 *  list and the help line say so. */
function LanguageRow() {
  const inUse = LANGUAGES.find((language) => language.tag === lang());
  const help = [
    t('settings.appearance.language_help'),
    !inUse?.checked && t('settings.appearance.language_unchecked_note'),
  ];
  const options = (checked: boolean) =>
    LANGUAGES.filter((language) => !!language.checked === checked).map(({ tag, name }) => (
      <option key={tag} value={tag} lang={tag}>
        {name}
      </option>
    ));

  return (
    <SelectRow
      id="language"
      label={t('settings.appearance.language')}
      help={help.filter(Boolean).join(' ')}
      value={storedLanguage()}
      onChange={setLanguage}
    >
      <option value="">{t('settings.appearance.language_browser')}</option>
      <optgroup label={t('settings.appearance.language_checked')}>{options(true)}</optgroup>
      <optgroup label={t('settings.appearance.language_unchecked')}>{options(false)}</optgroup>
    </SelectRow>
  );
}

interface FormatRowProps extends Pick<SelectRowProps, 'id' | 'label' | 'help' | 'value' | 'onChange'> {
  formats: string[];
  /** What a date or a time reads like in one. */
  example: (format: string) => string;
}

const FormatRow = ({ formats, example, ...row }: FormatRowProps) => (
  <SelectRow {...row}>
    <option value="">{t('settings.appearance.format_language')}</option>
    {formats.map((format) => (
      <option key={format} value={format}>
        {example(format)}
      </option>
    ))}
  </SelectRow>
);

const LayoutRow = () => (
  <SelectRow
    id="layout"
    label={t('settings.appearance.layout')}
    help={t('settings.appearance.layout_help')}
    value={layoutChoice()}
    onChange={(layout) => setLayoutChoice(layout as Layout)}
  >
    <option value="finstats">FinStats</option>
    <option value="simple">{t('settings.appearance.layout_simple')}</option>
  </SelectRow>
);

/** The menu, the side it sits on where it has one (not a dock, not a command bar), and where search opens. */
function MenuRows() {
  const simple = isSimple(),
    onPhone = usePhone();
  const mobile = useShared(mobileNav),
    desktop = useShared(desktopNav);
  const [search, setSearch] = useState(searchMode);
  const desktopStyle = desktopStyleOf(desktop.style);
  const styles = (all: { key: string; label: string }[]) =>
    all.map(({ key, label }) => (
      <option key={key} value={key}>
        {label}
      </option>
    ));

  return (
    <>
      <SelectRow
        confirms
        hidden={simple || !onPhone}
        id="mobile_menu"
        label={t('settings.appearance.phone_menu')}
        help={t('settings.appearance.phone_menu_help')}
        value={mobileStyleOf(mobile)}
        onChange={setMobileNav}
      >
        {styles(MOBILE_STYLES)}
      </SelectRow>
      <SelectRow
        confirms
        hidden={simple || onPhone}
        id="desktop_menu"
        label={t('settings.appearance.menu')}
        help={t('settings.appearance.menu_help')}
        value={desktopStyle}
        onChange={(style) => setDesktopNav({ style })}
      >
        {styles(DESKTOP_STYLES)}
      </SelectRow>
      <SwitchRow
        hidden={simple || onPhone || !sideOf(desktopStyle, 'left')}
        id="desktop_side"
        label={t('settings.appearance.menu_right')}
        help={t('settings.appearance.menu_right_help')}
        checked={desktop.side === 'right'}
        onSave={async (right) => setDesktopNav({ side: right ? 'right' : 'left' })}
      />
      <SelectRow
        confirms
        hidden={simple}
        id="search_mode"
        label={t('settings.appearance.search_opens')}
        help={t('settings.appearance.search_opens_help')}
        value={search}
        onChange={(mode) => {
          setSearchMode(mode as SearchMode);
          setSearch(mode as SearchMode);
        }}
      >
        <option value="menu">{t('settings.appearance.search_in_menu')}</option>
        <option value="page">{t('settings.appearance.search_in_page')}</option>
      </SelectRow>
    </>
  );
}

// ---------------------------------------------------------------- the preset

const CREATE = 'https://finui.finstats.no/create/';

/** The code in anything that holds one: the code itself, the install line, an address of FinUI create. */
function codeIn(text: string): string {
  const found =
    /sh -s --\s+([0-9a-z]+)/.exec(text) ?? /[?&]preset=([0-9a-z]+)/.exec(text) ?? /^\s*([0-9a-z]*)\s*$/.exec(text);
  return found?.[1] ?? text.trim();
}

/** Reads FinUI's stylesheet again, with the preset in it, and drops the old one once the new one is in, so the page never
 *  shows unstyled. Your other pages get it when they are next loaded. */
function restyle(): void {
  const old = document.querySelector('link[rel="stylesheet"][href^="/assets/finui.css"]');
  if (!old) return;
  const next = document.createElement('link');
  next.rel = 'stylesheet';
  next.href = `/assets/finui.css?at=${Date.now()}`;
  next.addEventListener('load', () => old.remove(), { once: true });
  old.after(next);
}

function PresetRow({ code, onSaved }: { code: string; onSaved: (code: string) => void }) {
  const input = useRef<HTMLInputElement>(null);
  const saving = useSave();

  const save = (wanted: string) =>
    saving.run(async () => {
      const { finui_preset } = await api.put('/me/appearance', { finui_preset: wanted });
      input.current!.value = finui_preset;
      restyle();
      onSaved(finui_preset);
    });
  const saveTyped = () => save(codeIn(input.current!.value));
  function onKeyDown(e: KeyboardEvent) {
    if (e.key !== 'Enter') return;
    e.preventDefault();
    void saveTyped();
  }

  return (
    <SettingRow
      id="finui_preset"
      label={t('settings.appearance.preset')}
      labelFor="f-finui_preset"
      help={t('settings.appearance.preset_help')}
      error={<Problem id="finui_preset-err">{saving.error?.message}</Problem>}
    >
      <div className="fui-field__row">
        <SavedNote saved={saving.saved} />
        <input
          ref={input}
          className="fui-field__input mono"
          id="f-finui_preset"
          type="text"
          autoComplete="off"
          spellCheck="false"
          placeholder={t('settings.appearance.preset_placeholder')}
          aria-invalid={saving.error ? true : undefined}
          aria-describedby="finui_preset-help"
          defaultValue={code}
          onKeyDown={onKeyDown}
        />
        <Button size="sm" busy={saving.busy && t('settings.common.saving')} onClick={saveTyped}>
          {t('common.save')}
        </Button>
        <Button size="sm" variant="ghost" hidden={!code} onClick={() => save('')}>
          {t('settings.appearance.reset')}
        </Button>
      </div>
    </SettingRow>
  );
}

/** What a code chooses: each axis that is not left as it is, in the language in use where the catalogue has words for it.
 *  A palette's or a font's own name (Nord, Inter) is the same in every language. */
const chosenIn = ({ axes }: Presets, code: string) =>
  axes.flatMap((axis, i) => {
    const option = axis.options[parseInt(code[i] || '0', 36)];
    if (!option || option === axis.options[0]) return [];
    return {
      axis: tOr(`settings.appearance.preset_axis.${axis.key}`, axis.label),
      option: tOr(`settings.appearance.preset_option.${option.key}`, option.label),
    };
  });

function PresetMeaning({ presets, code }: Look) {
  const chosen = chosenIn(presets, code);
  return (
    <div className="fui-setting-row__notes">
      {chosen.length ? (
        <Facts>
          {chosen.map(({ axis, option }) => (
            <Fact key={axis} label={axis}>
              {option}
            </Fact>
          ))}
        </Facts>
      ) : (
        <p className="fui-field__help">{t('settings.appearance.preset_default')}</p>
      )}
      <p className="fui-field__help">
        <Button size="sm" href={code ? `${CREATE}?preset=${code}` : CREATE} target="_blank" rel="noopener noreferrer">
          <Icon name="sliders" size={14} />
          {code ? t('settings.appearance.preset_change') : t('settings.appearance.preset_make')}
          <Icon name="external" size={14} />
        </Button>
      </p>
    </div>
  );
}

const onDesktop = () => !isSimple() && !phone.matches;
const onPhone = () => !isSimple() && phone.matches;

export const appearance: SettingsSection = {
  key: 'appearance',
  label: t('settings.sections.appearance.label'),
  sub: t('settings.sections.appearance.sub'),
  group: t('settings.groups.account'),
  icon: 'sliders',
  visible: () => true,
  entries: [
    { id: 'language', label: t('settings.appearance.language'), hint: t('settings.appearance.language_hint') },
    { id: 'date_format', label: t('settings.appearance.date_format'), hint: t('settings.appearance.date_format_hint') },
    { id: 'time_format', label: t('settings.appearance.time_format'), hint: t('settings.appearance.time_format_hint') },
    { id: 'layout', label: t('settings.appearance.layout'), hint: t('settings.appearance.layout_hint') },
    {
      id: 'desktop_menu',
      label: t('settings.appearance.menu'),
      hint: t('settings.appearance.menu_hint'),
      visible: onDesktop,
    },
    {
      id: 'desktop_side',
      label: t('settings.appearance.menu_right'),
      hint: t('settings.appearance.menu_right_hint'),
      visible: onDesktop,
    },
    {
      id: 'search_mode',
      label: t('settings.appearance.search_opens'),
      hint: t('settings.appearance.search_opens_hint'),
      visible: () => !isSimple(),
    },
    {
      id: 'mobile_menu',
      label: t('settings.appearance.phone_menu'),
      hint: t('settings.appearance.phone_menu_hint'),
      visible: onPhone,
    },
    {
      id: 'finui_preset',
      label: t('settings.appearance.preset'),
      hint: t('settings.appearance.preset_hint'),
      visible: () => !isSimple(),
    },
  ],
  Section: AppearanceSection,
};
