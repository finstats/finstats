// /for-you: films and shows picked for the person signed in, from what they watch. Films and shows are separate lists,
// never one. Every visit and every "New picks" is a new draw from scores the server keeps; nothing is worked out here.
// Best matches is the other tab: the highest scores in order, the same every time.
// What a person says (like, dislike, "Do not recommend") goes to the server, which works the picks out again.

import { useEffect, useRef, useState } from 'react';
import { Poster } from '@/components/media';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Combobox, type ComboboxOption } from '@/components/ui/combobox';
import { EmptyState } from '@/components/ui/empty';
import { ErrorState } from '@/components/ui/error';
import { Icon } from '@/components/ui/icon';
import { Modal } from '@/components/ui/modal';
import { PageHeader } from '@/components/ui/page-header';
import { Segmented } from '@/components/ui/segmented';
import { Skeleton } from '@/components/ui/skeleton';
import { Slider } from '@/components/ui/slider';
import { toast } from '@/components/ui/toast';
import { Toggle } from '@/components/ui/toggle';
import { cn } from '@/finui/cn';
import { api, isAbort } from '@/lib/api';
import { openDialog, type DialogProps } from '@/lib/dialogs';
import { languageName } from '@/lib/format';
import { useSignal, useTitle } from '@/lib/hooks';
import { lang, t } from '@/lib/i18n';
import { store } from '@/lib/store';

const COUNT = 12;
// Best matches is a list to read down, not a handful to draw: more of it at once.
const BEST_COUNT = 36;
type Kind = 'movie' | 'show';
type Mode = 'picks' | 'best';

interface Item {
  id: string;
  name: string;
  type?: string;
  year?: number | null;
  genres?: string[];
  seen?: boolean;
  match?: number | null;
  poster_id?: string | null;
  /** A collection's films. */
  items?: Item[];
}
interface Draw { items: Item[]; feature_blocked?: boolean }
interface Reason { kind: string; label: string; points: number; watched?: number; examples?: string[] }
interface Why { kind: Kind; name: string; match: number; reasons?: Reason[]; seen?: boolean; watchlist?: boolean; rating?: number | null; rating_points?: number }
interface Block { target: string; label: string }
interface Chance { randomness: number; wildcard_pct: number; own_randomness: number | null; own_wildcard_pct: number | null; server_randomness: number; server_wildcard_pct: number }

/** A choice kept in this browser. */
function useKept<T extends string>(key: string, fallback: T, allowed?: readonly T[]): [T, (v: T) => void] {
  const [value, setValue] = useState<T>(() => {
    const kept = store.get(key) as T | null;
    return kept && (!allowed || allowed.includes(kept)) ? kept : fallback;
  });
  return [value, (v: T) => { store.set(key, v); setValue(v); }];
}

const fail = (e: unknown) => { if (!isAbort(e)) toast({ text: t('pages.for_you.failed', { error: (e as Error).message }), tone: 'critical' }); };

export function ForYouPage() {
  useTitle(t('pages.for_you.title'));
  const signal = useSignal();
  const [kind, setKind] = useKept<Kind>('finstats.for_you.kind', 'movie', ['movie', 'show']);
  const [mode, setMode] = useKept<Mode>('finstats.for_you.mode', 'picks', ['picks', 'best']);
  // On unless they turned it off: what they watched stays out of the picks.
  const [hideSeen, setHideSeen] = useKept<'0' | '1'>('finstats.for_you.hide_seen', '1');
  // On unless they turned it off: three or more of one collection come as one card.
  const [showSets, setShowSets] = useKept<'0' | '1'>('finstats.for_you.collections', '1');
  // Off unless they turned it on: how well each title matches, as a percentage.
  const [showMatch, setShowMatch] = useKept<'0' | '1'>('finstats.for_you.match', '0');
  const [genre, setGenre] = useState('');
  const [genres, setGenres] = useState<ComboboxOption[]>();
  const [drawn, setDrawn] = useState<{ data?: Draw; error?: unknown; busy: boolean }>({ busy: true });
  const [blocks, setBlocks] = useState<Block[] | null>(null);
  const [turn, setTurn] = useState(0);
  const best = mode === 'best';

  useEffect(() => {
    let live = true;
    setDrawn((was) => ({ ...was, busy: true }));
    api.get('/me/recommendations', {
      kind, count: best ? BEST_COUNT : COUNT, feature: genre || undefined, seen: hideSeen === '1' ? undefined : 1,
      collections: showSets === '1' ? undefined : 0, best: best ? 1 : undefined,
    }, { signal }).then((data: Draw) => { if (live) setDrawn({ data, busy: false }); }, (error) => { if (live && !isAbort(error)) setDrawn({ error, busy: false }); });
    return () => { live = false; };
  }, [kind, mode, genre, hideSeen, showSets, turn]);

  useEffect(() => {
    setGenres(undefined);
    api.get('/me/recommendations/features', { kind, of: 'genre' }, { signal })
      .then((d: { features?: { feature: string; label: string }[] }) => setGenres((d.features || []).map((f) => ({ value: f.feature, label: f.label }))), () => setGenres([]));
  }, [kind]);

  const loadBlocks = () => api.get('/me/recommendations/blocks', null, { signal }).then((d: { blocks?: Block[] }) => setBlocks(d.blocks || []), () => {});
  useEffect(() => { void loadBlocks(); }, []);

  const redraw = () => setTurn((n) => n + 1);
  const changed = () => { void loadBlocks(); redraw(); };
  const genreLabel = genres?.find((g) => g.value === genre)?.label ?? genre.replace(/^genre:/, '');

  async function unblock(target: string) {
    try {
      await api.del(`/me/recommendations/blocks?target=${encodeURIComponent(target)}`);
      changed();
    } catch (e) { fail(e); }
  }

  return (
    <>
      <PageHeader title={t('pages.for_you.title')} sub={t(best ? 'pages.for_you.best_sub' : 'pages.for_you.sub')} />
      <div className="fy-toolbar">
        <Segmented label={t('pages.for_you.mode_label')} value={mode} onChange={setMode}
          options={[{ value: 'picks', label: t('pages.for_you.picks') }, { value: 'best', label: t('pages.for_you.best') }]} />
        <Segmented label={t('pages.for_you.kind_label')} value={kind} onChange={(v) => { setKind(v); setGenre(''); }}
          options={[{ value: 'movie', label: t('pages.for_you.films') }, { value: 'show', label: t('pages.for_you.shows') }]} />
        <div className="fy-genre">
          <Combobox options={genres} value={genre} onChange={(v) => setGenre(v || '')} iconName="filter"
            label={t('pages.for_you.genre_label')} allLabel={t('pages.for_you.any_genre')} placeholder={t('pages.for_you.any_genre')} />
        </div>
        {genre && !drawn.data?.feature_blocked && (
          <div className="fy-genre-block">
            <Button variant="ghost" size="sm" onClick={() => confirmBlock(genre, genreLabel, changed)}>
              <Icon name="ban" size={14} />{t('pages.for_you.block_genre', { label: genreLabel })}
            </Button>
          </div>
        )}
        <span className="fy-spacer" />
        {!best && <Button onClick={redraw}><Icon name="shuffle" size={14} />{t('pages.for_you.refresh')}</Button>}
      </div>
      <div className="fy-options">
        <Option label={t('pages.for_you.hide_seen')} on={hideSeen === '1'} set={(v) => setHideSeen(v ? '1' : '0')} />
        <Option label={t('pages.for_you.show_collections')} on={showSets === '1'} set={(v) => setShowSets(v ? '1' : '0')} />
        <Option label={t('pages.for_you.show_match')} on={showMatch === '1'} set={(v) => setShowMatch(v ? '1' : '0')} />
      </div>
      <div className="fy-results" aria-busy={drawn.busy || undefined}>
        {drawn.error && !drawn.data
          ? <ErrorState error={drawn.error} onRetry={redraw} />
          : !drawn.data
            ? <ul className="wl-grid">{[0, 1, 2, 3, 4, 5].map((i) => <li key={i}><Skeleton className="wl-sk" /></li>)}</ul>
            : <Results data={drawn.data} genre={genre} genreLabel={genreLabel} showMatch={showMatch === '1'} onUnblock={unblock} onChanged={changed} />}
      </div>
      <section className="fy-blocked" aria-label={t('pages.for_you.blocked_head')}>
        {blocks && (
          <>
            <h2 className="wl-group-head">{t('pages.for_you.blocked_head')}<span className="wl-count">{blocks.length}</span></h2>
            {blocks.length
              ? (
                <ul className="fy-blocked-list">
                  {blocks.map((b) => (
                    <li key={b.target}>
                      <span className="fy-blocked-label">{b.label}</span>
                      <Button size="sm" variant="ghost" aria-label={t('pages.for_you.undo_aria', { label: b.label })} onClick={() => unblock(b.target)}>
                        <Icon name="undo" size={13} />{t('pages.for_you.undo')}
                      </Button>
                    </li>
                  ))}
                </ul>
              )
              : <p className="fy-muted">{t('pages.for_you.blocked_none')}</p>}
          </>
        )}
      </section>
      {/* Best matches are the same every time and take no randomness: no sliders. */}
      {!best && <ChanceSettings onSaved={redraw} />}
    </>
  );
}

/** A switch for the page, kept in this browser. */
function Option({ label, on, set }: { label: string; on: boolean; set: (on: boolean) => void }) {
  const id = useRef(`fy-option-${Math.random().toString(36).slice(2)}`).current;
  return (
    <label className="fy-option">
      <Toggle checked={on} aria-labelledby={id} onChange={set} />
      <span id={id}>{label}</span>
    </label>
  );
}

interface ResultsProps { data: Draw; genre: string; genreLabel: string; showMatch: boolean; onUnblock: (target: string) => void; onChanged: () => void }

function Results({ data, genre, genreLabel, showMatch, onUnblock, onChanged }: ResultsProps) {
  const items = data.items || [];
  if (data.feature_blocked) {
    const label = genreLabel;
    return (
      <EmptyState title={t('pages.for_you.blocked_filter_title', { label })}
        action={<Button onClick={() => onUnblock(genre)}><Icon name="undo" size={14} />{t('pages.for_you.unblock', { label })}</Button>}>
        {t('pages.for_you.blocked_filter_sub', { label })}
      </EmptyState>
    );
  }
  if (!items.length) {
    return genre
      ? <EmptyState title={t('pages.for_you.empty_filter_title')}>{t('pages.for_you.empty_filter_sub')}</EmptyState>
      : <EmptyState title={t('pages.for_you.empty_title')}>{t('pages.for_you.empty_sub')}</EmptyState>;
  }
  return (
    <ul className="wl-grid fy-grid">
      {items.map((it) => (
        <li key={it.id} className={cn('wl-card', 'fy-card', it.type === 'BoxSet' && 'fy-set')}>
          {it.type === 'BoxSet' ? <SetCard set={it} showMatch={showMatch} onChanged={onChanged} /> : <Card it={it} showMatch={showMatch} onChanged={onChanged} />}
        </li>
      ))}
    </ul>
  );
}

/** How well it matches, when they asked to see it, and Watched when they asked to see what they watched too. A title's
 *  match opens why it matches; a collection's only says it. */
function Tags({ it, showMatch }: { it: Item; showMatch: boolean }) {
  const match = showMatch && it.match != null ? t('pages.for_you.match', { n: it.match }) : null;
  if (!match && !it.seen) return null;
  return (
    <div className="fy-tags">
      {match && (it.type === 'BoxSet'
        ? <Badge className="fy-match">{match}</Badge>
        : (
          <button type="button" className="fui-badge fy-match fy-match-btn" aria-label={t('pages.for_you.why_aria', { n: it.match!, title: it.name })}
            onClick={() => openDialog((dialog) => <WhyDialog {...dialog} it={it} />)}>
            {match}<Icon name="info" size={12} />
          </button>
        ))}
      {it.seen && <Badge className="fy-seen">{t('pages.for_you.watched')}</Badge>}
    </div>
  );
}

function Card({ it, showMatch, onChanged }: { it: Item; showMatch: boolean; onChanged: () => void }) {
  const [thumb, setThumb] = useState(0);
  const href = `/items/${it.id}`;
  const open = () => { api.post('/me/recommendations/opened', { item_id: it.id }).catch(() => {}); };
  const sub = [it.year ? String(it.year) : null, ...(it.genres || []).slice(0, 2)].filter(Boolean).join(' · ');
  async function say(next: number) {
    const was = thumb;
    const now = thumb === next ? 0 : next;
    setThumb(now);
    try { await api.put(`/me/recommendations/feedback/${encodeURIComponent(it.id)}`, { thumb: now, rating: null }); } catch (e) { setThumb(was); fail(e); }
  }
  return (
    <>
      <a className="wl-poster" href={href} tabIndex={-1} aria-hidden="true" onClick={open}><Poster id={it.id} name={it.name} width={300} size="grid" /></a>
      <a className="wl-name" href={href} onClick={open}>{it.name}</a>
      <span className="wl-sub">{sub}</span>
      <Tags it={it} showMatch={showMatch} />
      <div className="fy-acts">
        <Button variant="icon" className={cn('fy-act', thumb === 1 && 'is-on')} aria-pressed={thumb === 1} aria-label={t('pages.for_you.like_aria', { title: it.name })} title={t('pages.for_you.like')} onClick={() => say(1)}>
          <Icon name="heart" size={15} />
        </Button>
        <Button variant="icon" className={cn('fy-act', thumb === -1 && 'is-on')} aria-pressed={thumb === -1} aria-label={t('pages.for_you.dislike_aria', { title: it.name })} title={t('pages.for_you.dislike')} onClick={() => say(-1)}>
          <Icon name="minus" size={15} />
        </Button>
        <Button variant="icon" className="fy-act" aria-label={t('pages.for_you.block_aria', { title: it.name })} title={t('pages.for_you.block')} onClick={() => confirmBlock(`title:${it.id}`, it.name, onChanged)}>
          <Icon name="ban" size={15} />
        </Button>
      </div>
    </>
  );
}

/** A collection: several of its films are among their best matches, so they come as one. Opening it lists them. */
function SetCard({ set, showMatch, onChanged }: { set: Item; showMatch: boolean; onChanged: () => void }) {
  const films = set.items || [];
  const openSet = () => openDialog((dialog) => (
    <Modal {...dialog} title={set.name} wide>
      <p className="fy-muted">{t('pages.for_you.collection_sub', { count: films.length })}</p>
      <ul className="wl-grid fy-set-list">
        {films.map((it) => <li key={it.id} className="wl-card fy-card"><Card it={it} showMatch={showMatch} onChanged={() => { dialog.onClose(); onChanged(); }} /></li>)}
      </ul>
    </Modal>
  ));
  return (
    <>
      <button type="button" className="wl-poster fy-set-poster" aria-label={t('pages.for_you.collection_open', { name: set.name, count: films.length })} onClick={openSet}>
        <Poster id={set.poster_id} name={set.name} width={300} size="grid" />
        <span className="fy-set-count" aria-hidden="true"><Icon name="layers" size={13} />{String(films.length)}</span>
      </button>
      <button type="button" className="wl-name fy-set-name" onClick={openSet}>{set.name}</button>
      <span className="wl-sub">{t('pages.for_you.collection_count', { count: films.length })}</span>
      <Tags it={set} showMatch={showMatch} />
    </>
  );
}

/** Why a title matches: what counted for and against it, each with what they watched that has it. */
function WhyDialog({ open, onClose, it }: DialogProps & { it: Item }) {
  const signal = useSignal();
  const [why, setWhy] = useState<Why | null>(null);
  useEffect(() => {
    api.get(`/me/recommendations/why/${encodeURIComponent(it.id)}`, null, { signal }).then(setWhy, (e) => { fail(e); onClose(); });
  }, []);
  if (!why) return <Modal open={open} onClose={onClose} title={t('pages.for_you.why_head', { n: it.match ?? 0 })}><Skeleton className="wl-sk" /></Modal>;
  const films = why.kind === 'movie';
  const and = (list: string[]) => new Intl.ListFormat(lang(), { type: 'conjunction' }).format(list);
  const name = (r: Reason) => (r.kind === 'lang' ? languageName(r.label) : r.label);
  const reasons = why.reasons || [];
  const top = Math.max(...reasons.map((r) => Math.abs(r.points)), 0.01);
  const row = (r: Reason) => (
    <li key={`${r.kind}:${r.label}`} className={cn('fy-why-row', r.points < 0 && 'is-against')}>
      <div className="fy-why-head">
        <span className="fy-why-label">{name(r)}</span>
        <span className="fy-why-kind">{t(`pages.for_you.kinds.${r.kind}`)}</span>
      </div>
      <span className="fy-why-bar" aria-hidden="true"><span style={{ width: `${Math.round((Math.abs(r.points) / top) * 100)}%` }} /></span>
      <p className="fy-why-sub">
        {r.watched
          ? t(films ? 'pages.for_you.why_watched_films' : 'pages.for_you.why_watched_shows', { count: r.watched, examples: and(r.examples || []) })
          : t('pages.for_you.why_watched_none')}
      </p>
    </li>
  );
  const pros = reasons.filter((r) => r.points > 0);
  const cons = reasons.filter((r) => r.points < 0);
  const extra = [
    why.seen ? t('pages.for_you.why_seen') : null,
    why.watchlist ? t('pages.for_you.why_watchlist') : null,
    why.rating != null && (why.rating_points ?? 0) >= 0.05 ? t('pages.for_you.why_rating_good', { rating: why.rating.toFixed(1) }) : null,
    why.rating != null && (why.rating_points ?? 0) <= -0.05 ? t('pages.for_you.why_rating_low', { rating: why.rating.toFixed(1) }) : null,
  ].filter((x): x is string => !!x);
  return (
    <Modal open={open} onClose={onClose} title={t('pages.for_you.why_head', { n: why.match })}>
      <div className="fy-why">
        <p>{t(films ? 'pages.for_you.why_intro_films' : 'pages.for_you.why_intro_shows', { title: why.name, n: why.match })}</p>
        {pros.length > 0 && <><h3 className="fy-why-group">{t('pages.for_you.why_for')}</h3><ul className="fy-why-list">{pros.map(row)}</ul></>}
        {cons.length > 0 && <><h3 className="fy-why-group">{t('pages.for_you.why_against')}</h3><ul className="fy-why-list">{cons.map(row)}</ul></>}
        {extra.length > 0 && <ul className="fy-why-extra">{extra.map((x) => <li key={x}>{x}</li>)}</ul>}
      </div>
    </Modal>
  );
}

/** Asks before a block, saying how much it hides. A block is undone at any time, so the button is primary, not danger. */
function confirmBlock(target: string, label: string, onDone: () => void) {
  openDialog((dialog) => <BlockDialog {...dialog} target={target} label={label} onDone={onDone} />);
}

function BlockDialog({ open, onClose, target, label, onDone }: DialogProps & { target: string; label: string; onDone: () => void }) {
  const signal = useSignal();
  const [preview, setPreview] = useState<{ label?: string; movies?: number; shows?: number } | null>(null);
  const [busy, setBusy] = useState(false);
  const isTitle = target.startsWith('title:');
  useEffect(() => {
    api.get('/me/recommendations/blocks/preview', { target }, { signal }).then(setPreview, (e) => { fail(e); onClose(); });
  }, []);
  async function confirm() {
    setBusy(true);
    try {
      await api.post('/me/recommendations/blocks', { target });
      onClose();
      onDone();
    } catch (e) { setBusy(false); fail(e); }
  }
  return (
    <Modal open={open} onClose={onClose} title={t('pages.for_you.confirm_head')}>
      <div className="fy-confirm">
        <p>{isTitle ? t('pages.for_you.confirm_title_body', { title: label }) : t('pages.for_you.confirm_feature', { label: preview?.label || label })}</p>
        {!isTitle && preview && <p className="fy-confirm-count">{t('pages.for_you.confirm_count', { count: (preview.movies || 0) + (preview.shows || 0) })}</p>}
        <div className="fy-confirm-buttons">
          <Button onClick={onClose}>{t('pages.for_you.cancel')}</Button>
          <Button variant="primary" disabled={busy || !preview} onClick={confirm}><Icon name="ban" size={14} />{t('pages.for_you.confirm')}</Button>
        </div>
      </div>
    </Modal>
  );
}

/** How far down their list a draw may reach, and how many wildcards: their own, or the server's. */
function ChanceSettings({ onSaved }: { onSaved: () => void }) {
  const signal = useSignal();
  const [chance, setChance] = useState<Chance | null>(null);
  const pending = useRef<ReturnType<typeof setTimeout>>(undefined);
  const load = () => api.get('/me/recommendations/settings', null, { signal }).then(setChance, () => {});
  useEffect(() => { void load(); return () => clearTimeout(pending.current); }, []);
  if (!chance) return <section className="fy-chance" aria-label={t('pages.for_you.chance_head')} />;
  const save = (patch: Partial<Chance>) => {
    const next = { ...chance, ...patch };
    setChance(next);
    clearTimeout(pending.current);
    pending.current = setTimeout(() => {
      api.put('/me/recommendations/settings', { randomness: next.own_randomness, wildcard_pct: next.own_wildcard_pct }).then(onSaved, fail);
    }, 400);
  };
  const pct = (v: number) => t('pages.for_you.percent', { n: v });
  const reset = () => api.put('/me/recommendations/settings', { randomness: null, wildcard_pct: null }).then(() => { void load(); onSaved(); }, fail);
  return (
    <section className="fy-chance" aria-label={t('pages.for_you.chance_head')}>
      <div>
        <h2 className="wl-group-head">{t('pages.for_you.chance_head')}</h2>
        <p className="fy-muted">{t('pages.for_you.chance_sub')}</p>
        <Slider label={t('pages.for_you.randomness')} min={0} max={100} step={5} value={chance.randomness}
          onChange={(v) => save({ randomness: v, own_randomness: v })} />
        <Slider label={t('pages.for_you.wildcards')} min={0} max={50} step={5} value={chance.wildcard_pct} format={pct}
          onChange={(v) => save({ wildcard_pct: v, own_wildcard_pct: v })} />
        {(chance.own_randomness != null || chance.own_wildcard_pct != null) && (
          <Button size="sm" variant="ghost" onClick={reset}>
            <Icon name="undo" size={13} />{t('pages.for_you.use_server', { randomness: chance.server_randomness, wildcards: pct(chance.server_wildcard_pct) })}
          </Button>
        )}
      </div>
    </section>
  );
}
