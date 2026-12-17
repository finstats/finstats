import { type FocusEvent, type KeyboardEvent, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { flushSync } from 'react-dom';
import { Button } from '@/components/ui/button';
import { Icon } from '@/components/ui/icon';
import { Poster } from '@/components/media';
import { api, isAbort } from '@/lib/api';
import { t } from '@/lib/i18n';
import { can } from '@/lib/state';

const TYPING_MS = 150;

interface Found {
  items?: { id: string; name: string; year?: number | null; type?: string; image_item_id?: string | null }[];
  users?: { id: string; name: string }[];
}

/** The bar's search: a magnifier that opens a field in its place, with titles and people as they are typed. */
export function Search() {
  const [open, setOpen] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  const magnifier = useRef<HTMLButtonElement>(null);

  function closeByKey() {
    flushSync(() => setOpen(false));
    magnifier.current!.focus();
  }
  // Where the focus went is known only once it has: a press on nothing that takes the focus leaves it on the page.
  function onBlur({ relatedTarget }: FocusEvent) {
    if (box.current!.contains(relatedTarget)) return;
    setTimeout(() => { if (!box.current?.contains(document.activeElement)) setOpen(false); });
  }

  return (
    <div ref={box} className="simple-search" onBlur={onBlur}>
      {open ? <SearchField onEscape={closeByKey} onChosen={() => setOpen(false)} /> : (
        <Button
          ref={magnifier}
          variant="icon"
          className="simple-search__open"
          aria-label={t('search.label')}
          title={t('search.label')}
          onClick={() => setOpen(true)}
        >
          <Icon name="search" size={16} />
        </Button>
      )}
    </div>
  );
}

interface SearchFieldProps {
  onEscape: () => void;
  /** A result was opened. */
  onChosen: () => void;
}

function SearchField({ onEscape, onChosen }: SearchFieldProps) {
  const field = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const [query, setQuery] = useState('');
  const results = useResults(query);
  useLayoutEffect(() => field.current!.focus(), []);

  function onKeyDown(event: KeyboardEvent<HTMLElement>) {
    if (event.key === 'Escape') {
      event.stopPropagation();
      event.preventDefault();
      onEscape();
      return;
    }
    const rows = [...list.current!.querySelectorAll('a')];
    const at = rows.indexOf(document.activeElement as HTMLAnchorElement);   // -1: in the field
    const to = { ArrowDown: rows[at + 1], ArrowUp: at > 0 ? rows[at - 1] : field.current }[event.key];
    if (!to || to === document.activeElement) return;
    event.preventDefault();
    to.focus();
  }

  // Where the results hang on a phone, where they take the screen's width (simple.css): just under the field.
  const under = field.current && `${Math.round(field.current.getBoundingClientRect().bottom) + 8}px`;
  return (
    <>
      <input
        ref={field}
        className="simple-search__field"
        type="search"
        placeholder={t('search.placeholder_simple')}
        aria-label={t('search.label')}
        autoComplete="off"
        value={query}
        onChange={(event) => setQuery(event.currentTarget.value)}
        onKeyDown={onKeyDown}
      />
      <div
        ref={list}
        className="simple-search__results"
        role="listbox"
        aria-label={t('search.results')}
        style={{ '--simple-search-top': under } as React.CSSProperties}
        onKeyDown={onKeyDown}
        // Only once the press has opened the page: the link has to be there for that.
        onClick={(event) => { if ((event.target as Element).closest('a')) setTimeout(onChosen); }}
        // Safari focuses no link it presses: the field lost the focus to nothing, the list closed, and the click found no link.
        onMouseDown={(event) => { if ((event.target as Element).closest('a')) event.preventDefault(); }}
      >
        {results && <Results {...results} />}
      </div>
    </>
  );
}

interface ResultsProps {
  found?: Found;
  /** Why there are none. */
  failed?: string;
}

/** What `query` finds, once the typing rests; null before the first answer, and with nothing to look for. */
function useResults(query: string): ResultsProps | null {
  const [results, setResults] = useState<ResultsProps | null>(null);
  const words = query.trim();

  useEffect(() => {
    if (!words) { setResults(null); return; }
    const asked = new AbortController();
    const ask = () => api.get('/search', { q: words, limit: 8 }, { signal: asked.signal }).then(
      (found: Found) => setResults({ found }),
      (e: Error) => { if (!isAbort(e)) setResults({ failed: e.message }); },
    );
    const timer = setTimeout(ask, TYPING_MS);
    return () => {
      clearTimeout(timer);
      asked.abort();
    };
  }, [words]);

  return results;
}

function Results({ found, failed }: ResultsProps) {
  const titles = found?.items ?? [];
  const people = can('see_everyone') ? found?.users ?? [] : [];
  if (!titles.length && !people.length) return <div className="simple-search__none">{failed ?? t('search.no_match_short')}</div>;

  return (
    <>
      {titles.map((title) => (
        <a key={title.id} className="simple-search__row" href={`/items/${title.id}`} role="option">
          <Poster id={title.image_item_id || title.id} name={title.name} width={60} />
          <span>{title.name}</span>
          <span className="simple-search__kind">{title.year || title.type}</span>
        </a>
      ))}
      {people.map((person) => (
        <a key={person.id} className="simple-search__row" href={`/users/${person.id}`} role="option">
          <Icon name="user" size={16} />
          <span>{person.name}</span>
          <span className="simple-search__kind">{t('search.user')}</span>
        </a>
      ))}
    </>
  );
}
