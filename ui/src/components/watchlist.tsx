// The watchlist, wherever a film or a show is offered: one toggle, "Add to watchlist" / "On your watchlist".
// What is on the list is asked for once (GET /me/watchlist/keys) and shared by every toggle on the page, so a shelf of
// thirty posters asks nothing more; a change asks once again and every toggle on screen follows, because the same
// show can be offered twice on one page (an agenda lists each of its episodes).

import { type MouseEvent, useEffect, useState } from 'react';
import { Button } from '@/components/ui/button';
import { Icon } from '@/components/ui/icon';
import { toast } from '@/components/ui/toast';
import { cn } from '@/finui/cn';
import { api, isAbort, onViewCacheCleared } from '@/lib/api';
import { useLatest } from '@/lib/hooks';
import { t } from '@/lib/i18n';
import { state } from '@/lib/state';
import { shared, useShared } from '@/lib/store';

/** A film or a show: the library's own item, else its kind and the ids it is known by elsewhere. */
export interface Title {
  item_id?: string;
  kind?: string;
  tmdb_id?: string | number | null;
  tvdb_id?: string | number | null;
  title?: string;
  year?: number | null;
}

/** One title on the list, with every copy of it in the library. */
interface Entry { id: number; kind: string; item_ids: string[]; tmdb_id: string | null; tvdb_id: string | null }

/** An older server says nothing about watchlists, and then no page offers one. */
export const hasWatchlist = (): boolean => !!state.user?.features?.watchlist;

/** What can go on a list: films and shows, as Jellyfin types them. */
export const watchable = (type: string | null | undefined): boolean => type === 'Movie' || type === 'Series';

/** Whether the list can be asked about this title at all: there is a list, and the title can be named. */
const offered = (title: Title) =>
  hasWatchlist() && !!(title.item_id || ((title.tmdb_id != null || title.tvdb_id != null) && watchable(title.kind)));

// ---------------------------------------------------------------- the list

const listed = shared<Entry[] | null>(null);
let asked: Promise<Entry[]> | null = null;   // the list, on its way or here; null: ask again
let arrived: Promise<Entry[]> | null = null;   // the one whose answer is here
// Any write may have changed it (and a sign-out certainly has): it is asked for again next time.
onViewCacheCleared(() => { asked = null; });

function entries(): Promise<Entry[]> {
  if (asked) return asked;
  const mine: Promise<Entry[]> = api.get('/me/watchlist/keys').then(
    (answer) => {
      const list = answer.entries || [];
      arrived = mine;
      if (!asked || asked === mine) listed.set(list);   // else a newer answer is on its way
      return list;
    },
    (e) => {
      if (asked === mine) asked = null;
      throw e;
    },
  );
  return asked = mine;
}

/** Is it known what is on the list? Asked for, when it is not. An answer that never comes leaves it unknown, and so does a
 *  server without one. */
export function useWatchlistKnown(): boolean {
  const [known, setKnown] = useState(() => asked !== null && asked === arrived);
  useEffect(() => { if (hasWatchlist()) entries().then(() => setKnown(true), () => {}); }, []);
  return known;
}

const same = (a: string | null, b: string | number | null | undefined) => b != null && a === String(b);

/** The entry that stands for this title: any copy of it in the library, or the same kind and one of its ids. */
function entryFor(list: Entry[], title: Title): Entry | undefined {
  return list.find((e) =>
    (title.item_id && e.item_ids.includes(title.item_id)) ||
    (e.kind === title.kind && (same(e.tmdb_id, title.tmdb_id) || same(e.tvdb_id, title.tvdb_id))));
}

const changed = new Set<() => void>();
/** `fn` is called when a toggle or a menu has put a title on the list or taken one off: for a page that shows the list. */
export function useWatchlistChange(fn: () => void): void {
  const latest = useLatest(fn);
  useEffect(() => {
    const on = () => latest.current();
    changed.add(on);
    return () => { changed.delete(on); };
  }, []);
}

/** Put a title on the list, or take its entry off, and let every toggle on screen know. */
async function flip(title: Title, entry: Entry | undefined): Promise<void> {
  if (entry) await api.del(`/me/watchlist/${entry.id}`);
  else await api.post('/me/watchlist', title.item_id ? { item_id: title.item_id } : title);
  asked = null;   // whoever asked while that was on its way was told of the list before it
  for (const fn of changed) fn();
  await entries();
}

// ---------------------------------------------------------------- offered

/** The watchlist as a context menu's item, for a film or a show. It says which way it goes once the list is known (at
 *  once, when a toggle on the page has asked already), and goes. Null on a server without watchlists, or for a title
 *  that cannot be named. */
export function watchMenuItem(title: Title) {
  if (!offered(title)) return null;

  const later = entries().then((list) => {
    const entry = entryFor(list, title);
    const change = async () => {
      try {
        await flip(title, entry);
      } catch (e) {
        // The menu has closed by the time an answer comes, so a refusal (a full list, the server away) is said in a notice.
        const error = (e as Error).message;
        toast({
          text: entry ? t('watchlist_toggle.remove_failed', { error }) : t('watchlist_toggle.add_failed', { error }),
          tone: 'critical',
        });
      }
    };
    return {
      label: entry ? t('watchlist_toggle.remove') : t('watchlist_toggle.add'),
      icon: 'bookmark' as const,
      onSelect: () => { void change(); },
    };
  });
  return { label: t('terms.watchlist'), icon: 'bookmark' as const, later };
}

export interface WatchToggleProps {
  title: Title;
  /** An icon alone, for a row, a card or a search result, named for screen readers by `name`. */
  compact?: boolean;
  name?: string;
  /** A click leaves the focus where it was (the search field). */
  keepFocus?: boolean;
  /** Offered on an episode or a season: it says that it is the show that goes on the list. */
  ofShow?: boolean;
}

/** The toggle for one film or show. Hidden until the list is known; nothing at all on a server without watchlists, or for
 *  a title that cannot be named. */
export function WatchToggle(props: WatchToggleProps) {
  return offered(props.title) ? <Toggle {...props} /> : null;
}

function Toggle({ title, compact, name, keepFocus, ofShow }: WatchToggleProps) {
  const list = useShared(listed);
  const known = useWatchlistKnown();
  const [busy, setBusy] = useState(false);
  const [refused, setRefused] = useState('');

  const entry = list ? entryFor(list, title) : undefined;
  const add = ofShow ? t('watchlist_toggle.add_show') : t('watchlist_toggle.add');
  const on = ofShow ? t('watchlist_toggle.show_on') : t('watchlist_toggle.on');
  const takeOff = ofShow ? t('watchlist_toggle.show_on_title') : t('watchlist_toggle.on_title');
  const words = entry ? on : add;
  const alone = compact && {
    'aria-label': name ? t('watchlist_toggle.named', { words, name }) : words,
    title: entry ? takeOff : add,
  };

  async function press(e: MouseEvent) {
    // On a card or a search result the toggle sits beside a link: the click is the toggle's alone.
    e.preventDefault();
    e.stopPropagation();
    setBusy(true);
    setRefused('');
    try {
      await flip(title, entry);
    } catch (error) {
      if (!isAbort(error)) setRefused((error as Error).message);
    } finally {
      setBusy(false);
    }
  }

  return (
    <span className={cn('wl', compact && 'wl-is-compact')}>
      <Button
        variant={compact ? 'icon' : 'default'}
        className={cn('wl-toggle', compact && 'wl-compact', entry && 'is-on')}
        hidden={!known || !list}
        disabled={busy}
        aria-pressed={!!entry}
        onMouseDown={keepFocus ? (e) => e.preventDefault() : undefined}
        onClick={press}
        {...alone}
      >
        <Icon name="bookmark" size={compact ? 16 : 14} />
        {!compact && <span>{words}</span>}
      </Button>
      <span className="wl-error" role="status">{refused}</span>
    </span>
  );
}
