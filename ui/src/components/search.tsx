// Search (Ctrl+Space, or the menu's own): FinUI's search run against FinStats: a page, a user, anything in the library, or
// someone who is in it. Where it lives (the menu, or the page) is components/search-host's business; this only answers the words.

import { type Ref, type RefObject, useEffect, useMemo, useState } from 'react';
import { Avatar, Poster } from '@/components/media';
import { Icon } from '@/components/ui/icon';
import { type SearchGroup, SearchPanel, type SearchRow } from '@/components/ui/search';
import { useWatchlistKnown, watchable, WatchToggle } from '@/components/watchlist';
import { api, type ApiError, isAbort } from '@/lib/api';
import { t } from '@/lib/i18n';
import { type NavItem, navItems } from '@/lib/nav';

/** A result, and the page it opens. */
interface Row extends SearchRow { href: string }
type Group = SearchGroup<Row>;

/** `/api/search`. */
interface Found {
  users?: { id: string; name: string }[];
  items?: { id: string; name: string; type: string; sub?: string | null; year?: number | null; image_item_id?: string | null }[];
  people?: Credited[];
}
interface Credited { id: string; name: string; has_image?: boolean; is_actor?: boolean; is_director?: boolean; titles?: number }

const TYPING_MS = 150;
const TYPE: Record<string, string> = {
  Movie: t('item_type.Movie'),
  Series: t('item_type.Series'),
  MusicAlbum: t('item_type.MusicAlbum'),
  Audio: t('item_type.Audio'),
  Episode: t('item_type.Episode'),
};

/** "Actor · 12 titles", "Director · 1 title", "Actor and director · 4 titles". */
function creditOf({ is_actor, is_director, titles }: Credited): string {
  let role = t('credit.actor');
  if (is_director) role = is_actor ? t('credit.actor_and_director') : t('credit.director');
  return titles ? `${role} · ${t('terms.title', { count: titles })}` : role;
}

/** The pages with every typed word in their name, in any order. */
function pagesFor(words: string, pages: NavItem[]): Group {
  const typed = words.toLowerCase().split(/\s+/).filter(Boolean);
  const named = pages.filter(({ label }) => typed.every((word) => label.toLowerCase().includes(word)));
  return {
    title: t('search.pages'),
    rows: named.map(({ label, href, icon }) => ({
      label,
      href,
      thumb: <span className="fui-search__icon"><Icon name={icon} size={15} /></span>,
    })),
  };
}

/** `canList`: a title can go on the watchlist. Not before the list is known, or the foot would offer keys that do nothing. */
function groupsOf({ users = [], items = [], people = [] }: Found, canList: boolean): Group[] {
  return [
    {
      title: t('search.users'),
      rows: users.map(({ id, name }) => ({ label: name, href: `/users/${id}`, thumb: <Avatar id={id} name={name} size={24} /> })),
    },
    {
      title: t('search.library'),
      rows: items.map((item) => ({
        label: item.name,
        href: `/items/${item.id}`,
        sub: [TYPE[item.type] || item.type, item.sub || item.year].filter(Boolean).join(' · '),
        thumb: <Poster id={item.image_item_id || item.id} name={item.name} size="xs" />,
        keep: canList && watchable(item.type) && <WatchToggle title={{ item_id: item.id }} compact name={item.name} keepFocus />,
      })),
    },
    {
      title: t('search.cast_and_crew'),
      rows: people.map((person) => ({
        label: person.name,
        href: `/people/${person.id}`,
        sub: creditOf(person),
        thumb: <Poster id={person.has_image ? person.id : null} name={person.name} size="xs" />,
      })),
    },
  ];
}

/** What the server found for `words`, a moment after they were typed; null until it has answered these words. */
function useFound(words: string): { found: Found; failed?: boolean } | null {
  const [answer, setAnswer] = useState<{ words: string; found: Found; failed?: boolean } | null>(null);
  useEffect(() => {
    if (!words) return;
    const abort = new AbortController();
    const typed = setTimeout(async () => {
      try {
        setAnswer({ words, found: await api.get('/search', { q: words, limit: 12 }, { signal: abort.signal }) });
      } catch (e) {
        if (!isAbort(e) && (e as ApiError).status !== 401) setAnswer({ words, found: {}, failed: true });
      }
    }, TYPING_MS);
    return () => { clearTimeout(typed); abort.abort(); };
  }, [words]);
  return answer?.words === words ? answer : null;
}

export interface FinStatsSearchProps {
  /** Opens what was chosen. */
  onPick: (href: string) => void;
  /** Esc, or the close button. */
  onEscape: () => void;
  ref?: Ref<HTMLDivElement>;
  inputRef?: RefObject<HTMLInputElement | null>;
}

export function FinStatsSearch({ onPick, onEscape, ref, inputRef }: FinStatsSearchProps) {
  const [typed, setTyped] = useState('');
  const words = typed.trim();
  const pages = useMemo(navItems, []);
  const answer = useFound(words);
  const listKnown = useWatchlistKnown();
  const groups = useMemo(() => (answer ? groupsOf(answer.found, listKnown) : []), [answer, listKnown]);

  let note = t('search.searching');
  if (answer) note = answer.failed ? t('search.unavailable') : t('search.no_match', { query: words });

  return (
    <SearchPanel<Row>
      ref={ref}
      inputRef={inputRef}
      placeholder={t('search.placeholder')}
      label={t('search.label')}
      value={typed}
      onChange={setTyped}
      groups={[pagesFor(words, pages), ...groups]}
      note={words ? note : undefined}
      onPick={(row) => onPick(row.href)}
      onEscape={onEscape}
    />
  );
}
