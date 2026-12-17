// Settings: one section on screen at a time, and a finder that knows every setting by name. Each section is a module
// under settings/; this page only decides which one is open. `/settings` itself lands on the first section the reader
// may see, and the anchors of the time when it was one long page are forwarded to the section that holds them now.

import { type KeyboardEvent, useRef, useState } from 'react';
import { Icon } from '@/components/ui/icon';
import { PageHeader } from '@/components/ui/page-header';
import { reveal, SectionLayout, SectionNav } from '@/components/ui/sections';
import { useListener, useTitle } from '@/lib/hooks';
import { t } from '@/lib/i18n';
import { navigate, nextEntry, type PageProps } from '@/lib/router';
import { useSection } from '@/lib/sections';
import { access } from '@/settings/access';
import { account } from '@/settings/account';
import { appearance } from '@/settings/appearance';
import { backups } from '@/settings/backups';
import { collection } from '@/settings/collection';
import type { SettingsSection } from '@/settings/common';
import { imports } from '@/settings/import';
import { jellyfin } from '@/settings/jellyfin';
import { keys } from '@/settings/keys';
import { network } from '@/settings/network';
import { publicProfile } from '@/settings/public';
import { security } from '@/settings/security';
import { connections, notifications } from '@/settings/services';
import { system } from '@/settings/system';
import { tasks } from '@/settings/tasks';
import { unlinked } from '@/settings/unlinked';

const SECTIONS = [
  jellyfin,
  access,
  collection,
  network,
  security,
  connections,
  notifications,
  backups,
  imports,
  unlinked,
  tasks,
  system,
  keys,
  appearance,
  publicProfile,
  account,
];
/** Where the anchors of the one long page went, so links and bookmarks from before still land. */
const LEGACY = {
  connections: 'connections',
  security: 'security',
  notifications: 'notifications',
  outbound: 'system',
  tasks: 'tasks',
  backups: 'backups',
  'import-jellystat': 'import',
  'import-streamystats': 'import',
  'import-missing': 'unlinked',
};

export function SettingsPage({ params, query }: PageProps) {
  const visible = SECTIONS.filter((section) => section.visible());
  const open = useSection('/settings', params, visible, LEGACY);
  useTitle(open && t('settings.page.title', { section: open.label }));
  if (!open) return null;

  return (
    <>
      <PageHeader title={t('nav.settings')} sub={open.sub} right={<Finder sections={visible} current={open.key} />} />
      <SectionLayout
        nav={<SectionNav base="/settings" sections={visible} current={open.key} label={t('settings.sections_label')} />}
      >
        <div className="fui-sections__body stack">
          <open.Section params={params} query={query} />
        </div>
      </SectionLayout>
    </>
  );
}

// ---------------------------------------------------------------- the finder

/** Something it can lead to: a section, or (with an `anchor`) a row in one. */
interface Entry {
  section: string;
  anchor: string | null;
  label: string;
  /** Said under it: the section it is in. */
  where: string;
  /** The words that find it: its own count for more than those of its hint. */
  labelWords: string[];
  hintWords: string[];
}

const MOST_HITS = 8;

/** The words of a text as they are compared: without case, accents or apostrophes. */
const wordsOf = (text: string) =>
  text
    .toLowerCase()
    .normalize('NFD')
    .replace(/[̀-ͯ’']/g, '')
    .split(/[^\p{L}\p{N}]+/u)
    .filter(Boolean);

const entriesOf = ({ key, label, sub, entries }: SettingsSection): Entry[] => [
  { section: key, anchor: null, label, where: sub, labelWords: wordsOf(label), hintWords: wordsOf(sub) },
  ...entries
    .filter((entry) => entry.visible?.() ?? true)
    .map((entry) => ({
      section: key,
      anchor: entry.id,
      label: entry.label,
      where: label,
      labelWords: wordsOf(entry.label),
      hintWords: wordsOf(`${entry.hint ?? ''} ${label}`),
    })),
];

/** How well an entry fits: every typed word must begin one of its words; 0 when one does not. */
function score(typed: string[], { labelWords, hintWords }: Entry): number {
  const scores = typed.map((word) => {
    if (labelWords.some((one) => one.startsWith(word))) return 2;
    return hintWords.some((one) => one.startsWith(word)) ? 1 : 0;
  });
  return scores.every(Boolean) ? scores.reduce<number>((sum, one) => sum + one, 0) : 0;
}

function find(entries: Entry[], text: string): Entry[] {
  const typed = wordsOf(text);
  if (!typed.length) return [];
  return entries
    .map((entry) => ({ entry, score: score(typed, entry) }))
    .filter((hit) => hit.score > 0)
    .sort((a, b) => b.score - a.score)
    .slice(0, MOST_HITS)
    .map((hit) => hit.entry);
}

const isEditing = (target: EventTarget | null) =>
  target instanceof HTMLElement &&
  (target.matches('input, textarea, select, [contenteditable]') || target.isContentEditable);

function Finder({ sections, current }: { sections: SettingsSection[]; current: string }) {
  const input = useRef<HTMLInputElement>(null);
  const [typed, setTyped] = useState('');
  const [hits, setHits] = useState<Entry[]>([]);
  const [chosen, setChosen] = useState(0);
  const close = () => setHits([]);

  // "/" from anywhere on the page goes to the finder, the way it does on GitHub.
  useListener(document, 'keydown', (e) => {
    if (e.key !== '/' || e.defaultPrevented || e.ctrlKey || e.metaKey || e.altKey || isEditing(e.target)) return;
    e.preventDefault();
    input.current!.focus();
    input.current!.select();
  });

  function type(text: string) {
    setTyped(text);
    setHits(find(sections.flatMap(entriesOf), text));
    setChosen(0);
  }
  function go({ section, anchor }: Entry) {
    type('');
    const url = `/settings/${section}${anchor ? `#${anchor}` : ''}`;
    if (section !== current) return navigate(url);
    history.pushState(nextEntry(), '', url);
    if (anchor) reveal(anchor, true);
    else window.scrollTo(0, 0);
  }

  function onKeyDown(e: KeyboardEvent) {
    const step = { ArrowDown: 1, ArrowUp: -1 }[e.key];
    if (step && hits.length) {
      e.preventDefault();
      setChosen((chosen + step + hits.length) % hits.length);
    } else if (e.key === 'Enter' && hits.length) {
      e.preventDefault();
      go(hits[chosen]!);
    } else if (e.key === 'Escape') {
      // It empties the field first; only an empty one lets the page's own Esc through.
      if (!typed && !hits.length) return input.current!.blur();
      e.stopPropagation();
      type('');
    }
  }

  return (
    <div className="fui-field__search settings-finder">
      <Icon name="search" size={14} />
      <input
        ref={input}
        className="fui-field__input fui-field__input--search settings-find"
        type="search"
        placeholder={t('settings.find')}
        aria-label={t('settings.find_label')}
        autoComplete="off"
        role="combobox"
        aria-expanded={hits.length > 0}
        aria-controls="settings-hits"
        aria-autocomplete="list"
        aria-keyshortcuts="/"
        aria-activedescendant={hits.length ? `settings-hit-${chosen}` : undefined}
        value={typed}
        onChange={(e) => type(e.currentTarget.value)}
        onKeyDown={onKeyDown}
        onBlur={close}
      />
      <kbd className="settings-find-key" aria-hidden="true">
        /
      </kbd>
      <ul
        className="settings-hits"
        id="settings-hits"
        role="listbox"
        aria-label={t('settings.matching')}
        hidden={!hits.length}
      >
        {hits.map((hit, i) => (
          <li
            key={`${hit.section}#${hit.anchor}`}
            className="settings-hit"
            role="option"
            id={`settings-hit-${i}`}
            aria-selected={i === chosen}
            onMouseDown={(e) => e.preventDefault()} // the focus stays in the field
            onClick={() => go(hit)}
          >
            <span className="settings-hit-label">{hit.label}</span>
            <span className="settings-hit-where">{hit.where}</span>
          </li>
        ))}
      </ul>
    </div>
  );
}
