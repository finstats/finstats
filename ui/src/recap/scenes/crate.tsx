import { type CSSProperties, type KeyboardEvent, type PointerEvent, useRef, useState } from 'react';
import { Icon } from '@/components/ui/icon';
import { Art, Burst, Eyebrow, Picture, Slide, trackOf, useScene, useStory, Veil, Words } from '@/recap/stage';
import type { Title } from '@/recap/types';
import { useYear } from '@/recap/year';
import { cn } from '@/finui/cn';
import { useLatest } from '@/lib/hooks';
import { duration } from '@/lib/format';
import { t, tNode } from '@/lib/i18n';

const MOST = 8;
const TELL_MS = 1800;
/** How far a slide has to go to flip a film, and how little of one is a tap, in px. */
const FAR_ENOUGH = 50, A_TAP = 6;

/** The year's films as a stack of cases to flip through, the film of the year last and dark until told. */
export function CrateScene() {
  const { recap, voice } = useYear();
  const story = useStory();
  const films = recap.play!.movies.slice(0, MOST).reverse(), last = films.length - 1;
  const [at, setAt] = useState(0);
  const [told, setTold] = useState(false);
  const here = useLatest(at);

  function show(wanted: number) {
    const next = Math.max(0, Math.min(last, wanted));
    setAt(next);
    if (next === last && !told) {
      // The year's film, dark at the front of the stack, then told after a beat.
      story.music(null);
      story.later(TELL_MS, tell);
      return;
    }
    story.music(trackOf(films[next]));
    if (next === last) story.pulse();
  }
  function tell() {
    setTold(true);
    story.pulse(1);
    if (here.current === last) story.music(trackOf(films[last]));
  }
  useScene(() => show(0));

  return (
    <Slide className="st-split">
      <Art>
        <Burst told={told} />
        <Stack films={films} at={at} told={told} onFlip={(by) => show(at + by)} />
      </Art>
      <Words>
        <Eyebrow>{t(`pages.recap.play.crate_eyebrow.${voice.form}`, { name: voice.who })}</Eyebrow>
        <About film={films[at]!} rank={films.length - at} told={told} />
      </Words>
    </Slide>
  );
}

/** What the words say of the film at the front: its place, or, of the first, nothing until it is told. */
function About({ film, rank, told }: { film: Title; rank: number; told: boolean }) {
  const { voice } = useYear();
  const first = rank === 1, secret = first && !told;
  const name = film.name || t('pages.recap.unknown_title');
  return (
    <>
      <h2 className="st-big st-in">
        {secret && t('pages.recap.play.crate_last')}
        {first && told && name}
        {!first && t('pages.recap.play.crate_title')}
      </h2>
      <p className="st-line st-in">
        {first && told && tNode('pages.recap.play.crate_last_line', {
          year: <strong>{film.sub}</strong>,
          times: <strong>{t('pages.recap.play.times_n', { count: film.plays ?? 0 })}</strong>,
          time: duration(film.watch_s),
        })}
        {!first && <><strong>#{rank}</strong>{`  ${film.name ?? ''}${film.sub ? ` · ${film.sub}` : ''}`}</>}
      </p>
      <p className="st-line st-in">
        {first && told && (
          <span className="st-chip">
            <Icon name="film" size={14} />
            {t(`pages.recap.play.film_of_year.${voice.form}`, { name: voice.who })}
          </span>
        )}
        {!first && t('pages.recap.play.crate_hint')}
      </p>
    </>
  );
}

interface StackProps { films: Title[]; at: number; told: boolean; onFlip: (by: 1 | -1) => void }

/** The cases. The front one follows the finger (or the mouse), leaning with it; let go past a little way and it flips, right
 *  to the next film, left back to the one before; short of that it springs back. A tap flips on. */
function Stack({ films, at, told, onFlip }: StackProps) {
  const story = useStory();
  const from = useRef<number | null>(null);
  const [dragged, setDragged] = useState(0);

  function onPointerDown(event: PointerEvent<HTMLDivElement>) {
    from.current = event.clientX;
    event.currentTarget.setPointerCapture(event.pointerId);
  }
  const onPointerMove = (event: PointerEvent) => from.current !== null && setDragged(event.clientX - from.current);
  function letGo() {
    from.current = null;
    setDragged(0);
  }
  function onPointerUp() {
    if (from.current === null) return;
    const far = dragged;
    letGo();
    if (far >= FAR_ENOUGH || Math.abs(far) < A_TAP) onFlip(1);
    else if (far <= -FAR_ENOUGH) onFlip(-1);
    else story.tick(0.6);
  }

  return (
    <div
      className="st-crate st-in"
      data-tap="1"
      role="group"
      tabIndex={0}
      aria-label={t('pages.recap.play.crate_aria')}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerUp}
      onPointerCancel={letGo}
      onKeyDown={(event: KeyboardEvent) => event.key === 'Enter' && onFlip(1)}
    >
      {films.map((film, i) => (
        <div
          key={film.id}
          className={cn('st-sleeve', i < at && 'is-flipped', i === at && 'is-front')}
          style={{
            '--i': i,
            '--n': films.length,
            '--k': Math.max(0, i - at),
            zIndex: films.length - Math.abs(i - at),
            ...(i === at && leaning(dragged)),
          }}
        >
          <Picture id={film.image_item_id} width={480} className="st-sleeve-img" />
          {i === films.length - 1 && <Veil told={told} />}
        </div>
      ))}
      <div className="st-crate-box" />
    </div>
  );
}

const leaning = (by: number): CSSProperties =>
  (Math.abs(by) > 4
    ? { transition: 'none', transform: `translateX(${by * 0.7}px) rotateY(${by * 0.09}deg) rotateZ(${by * 0.025}deg)` }
    : {});
