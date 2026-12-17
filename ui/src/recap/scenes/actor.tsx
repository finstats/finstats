import { type CSSProperties, type PointerEvent, type ReactNode, type Ref, useRef, useState } from 'react';
import { dayMonth, hoursOf } from '@/recap/format';
import {
  Art, Big, Burst, Line, NameLink, Picture, Slide, trackOf, useScene, useSlide, useStory, Veil, Words,
} from '@/recap/stage';
import type { PlayedPerson } from '@/recap/types';
import { periodOf, useYear } from '@/recap/year';
import { cn } from '@/finui/cn';
import { duration, num, parseDay } from '@/lib/format';
import { t, tNode } from '@/lib/i18n';

const TELL_MS = 2600;

/** One of the five actors, as a trading card: dealt face down, turned over, and turned again by a tap. The year's own comes
 *  as a dark card first, told after a beat. */
export function ActorScene({ rank, actor }: { rank: number; actor: PlayedPerson }) {
  const { voice } = useYear();
  const story = useStory();
  const first = rank === 1;
  const [told, setTold] = useState(!first);

  useScene(() => {
    const theirTheme = () => { if (actor.top_title) story.music(trackOf(actor.top_title)); };
    if (!first) {
      theirTheme();
      story.pulse(0.5);
      return;
    }
    story.later(story.still ? 0 : TELL_MS, () => {
      setTold(true);
      theirTheme();
      story.pulse(1);
    });
  });

  return (
    <Slide className={cn('st-split', first && 'st-gold', !told && 'is-waiting')}>
      {first && <Sparks />}
      <Art>
        <Burst told={first && told} />
        <TurningCard rank={rank} actor={actor} told={told} />
        <p className="st-hint-line st-in">{t('pages.recap.play.card_hint')}</p>
      </Art>
      <Words>
        <p className="st-rank st-in">
          {first ? t(`pages.recap.play.actor_of_year.${voice.form}`, { name: voice.who }) : `#${rank}`}
        </p>
        {first && <p className={cn('st-line st-tease', told && 'is-told')}>{t('pages.recap.play.card_tease')}</p>}
        <div className={cn('st-group', first && 'st-hush', first && told && 'is-revealed')}>
          <Big><NameLink href={`/people/${actor.id}`}>{actor.name}</NameLink></Big>
          <Line>{placeOf(actor)}</Line>
          <div className="st-wide-only st-in"><CardFacts actor={actor} /></div>
        </div>
      </Words>
    </Slide>
  );
}

/** The time together, and where this viewer stands among everybody here, where that may be said. */
function placeOf({ watch_s, place }: PlayedPerson): ReactNode {
  const time = <strong>{duration(watch_s)}</strong>;
  if (!place) return tNode('pages.recap.play.card_line', { time });
  if (place.position === 1) return tNode('pages.recap.play.card_line_top', { time });
  return tNode('pages.recap.play.card_line_place', { time, position: String(place.position), count: place.of });
}

const Sparks = () => (
  <div className="st-sparks" aria-hidden="true">
    {Array.from({ length: 18 }, (_, i) => <i key={i} style={{ '--i': i, '--x': (i * 37) % 100, '--y': (i * 61) % 100 }} />)}
  </div>
);

// ---------------------------------------------------------------- turning it

/** A turn in one animation: to edge-on, through it, and on. (Two animations left a frame between them where the card lay
 *  flat with the new face already showing.) */
interface Turn { from: string; edge: [before: string, after: string]; to: string; ms: [toEdge: number, fromEdge: number] }

const DEALT_AT = 'translateY(4%) scale(.64) rotateZ(-2deg)';
/** From the size the cards are fanned at in the pack. */
const DEAL: Turn = {
  from: `${DEALT_AT} rotateY(0deg)`,
  edge: [
    'translateY(1%) scale(.86) rotateZ(-1deg) rotateY(90deg)',
    'translateY(1%) scale(.86) rotateZ(-1deg) rotateY(-90deg)',
  ],
  to: 'scale(1) rotateY(0deg)',
  ms: [300, 420],
};
/** From the pack's own hand: already in its place and at its full size. */
const HANDED: Turn = {
  from: 'scale(1) rotateY(0deg)',
  edge: ['scale(.96) translateZ(40px) rotateY(90deg)', 'scale(.96) translateZ(40px) rotateY(-90deg)'],
  to: 'scale(1) rotateY(0deg)',
  ms: [260, 420],
};
/** As it lies, leaning after the pointer. */
const overFrom = (lean: string): Turn => ({
  from: `${lean} rotateY(0deg)`,
  edge: [`${lean} rotateY(90deg)`, `${lean} rotateY(-90deg)`],
  to: `${lean} rotateY(0deg)`,
  ms: [200, 260],
});

/** Turns `card`, changing its face (`swap`) on the very frame it is edge-on. */
async function turnOver(card: HTMLElement, { from, edge, to, ms: [toEdge, fromEdge] }: Turn, swap: () => void): Promise<void> {
  const half = toEdge / (toEdge + fromEdge);
  const turn = card.animate([
    { transform: from, offset: 0, easing: 'ease-in' },
    { transform: edge[0], offset: half },
    { transform: edge[1], offset: half + 0.0001, easing: 'cubic-bezier(.2,.9,.3,1.2)' },
    { transform: to, offset: 1 },
  ], { duration: toEdge + fromEdge });
  await new Promise<void>((edgeOn) => {
    const look = () => {
      if (turn.playState !== 'running' || Number(turn.currentTime) >= toEdge) edgeOn();
      else requestAnimationFrame(look);
    };
    requestAnimationFrame(look);
  });
  swap();
  await turn.finished.catch(() => {});   // refused when the slide is gone
}

type Face = 'cover' | 'front' | 'back';

/** The card on its slide: it turns over as it is dealt, leans after the pointer, and turns at every press. */
function TurningCard({ rank, actor, told }: { rank: number; actor: PlayedPerson; told: boolean }) {
  const story = useStory();
  const { phase, dealt } = useSlide();
  const card = useRef<HTMLDivElement>(null);
  const [face, setFace] = useState<Face>(story.still ? 'front' : 'cover');
  /** It is on its way: lying where it was dealt, or turning. */
  const [busy, setBusy] = useState<'dealt' | 'turning' | null>(story.still ? null : 'dealt');
  const [lean, setLean] = useState<CSSProperties>({});

  async function turn(how: Turn, swap: () => void) {
    const turned = turnOver(card.current!, how, swap);
    setBusy('turning');
    await turned;
    setBusy(null);
  }

  useScene(() => {
    if (story.still) return;
    story.later(dealt ? 140 : 420, () => {
      void turn(dealt ? HANDED : DEAL, () => {
        setFace('front');
        story.tick(1.6);
      });
    });
  });

  function onClick() {
    if (busy) return;
    const other = () => setFace((was) => (was === 'back' ? 'front' : 'back'));
    if (story.still) return other();
    const now = getComputedStyle(card.current!).transform;
    void turn(overFrom(now === 'none' ? '' : now), other);
  }
  function onPointerMove(event: PointerEvent) {
    const box = event.currentTarget.getBoundingClientRect();
    const x = (event.clientX - box.left) / box.width, y = (event.clientY - box.top) / box.height;
    setLean({
      '--rx': `${((0.5 - y) * 14).toFixed(2)}deg`,
      '--ry': `${((x - 0.5) * 18).toFixed(2)}deg`,
      '--gx': `${(x * 100).toFixed(1)}%`,
      '--gy': `${(y * 100).toFixed(1)}%`,
    });
  }

  return (
    <ActorCard
      ref={phase === 'staged' ? story.landing : undefined}
      card={card}
      rank={rank}
      actor={actor}
      face={face}
      told={told}
      pose={{ transition: busy ? 'none' : undefined, transform: busy === 'dealt' && !dealt ? DEALT_AT : undefined }}
      style={lean}
      onClick={onClick}
      onPointerMove={onPointerMove}
      onPointerLeave={() => setLean((was) => ({ ...was, '--rx': '0deg', '--ry': '0deg' }))}
    />
  );
}

// ---------------------------------------------------------------- the card itself

export interface ActorCardProps {
  rank: number;
  actor: PlayedPerson;
  face: Face;
  /** The year's actor is dark until told. */
  told: boolean;
  className?: string;
  style?: CSSProperties;
  ref?: Ref<HTMLButtonElement>;
  /** The card inside, which turns, and how it lies. */
  card?: Ref<HTMLDivElement>;
  pose?: CSSProperties;
  tabIndex?: number;
  onClick?: () => void;
  onPointerMove?: (event: PointerEvent) => void;
  onPointerLeave?: () => void;
}

export function ActorCard({ rank, actor, face, told, className, card, pose, ...holder }: ActorCardProps) {
  const { recap } = useYear();
  const { name, place, top_title: top } = actor;
  const strip = t('pages.recap.play.card_strip', { year: periodOf(recap), rank: String(rank) });
  return (
    <button
      type="button"
      className={cn('st-card-holder st-in', className)}
      data-tap="1"
      aria-label={t('pages.recap.play.card_aria', { name })}
      {...holder}
    >
      <div
        ref={card}
        className={cn('st-card', face === 'cover' && 'is-covered', face === 'back' && 'is-flipped')}
        style={pose}
      >
        <div className="st-card-face st-card-front">
          <span className={cn('st-card-strip', strip.length > 18 && 'is-long')}>{strip}</span>
          <Picture id={actor.has_image ? actor.id : null} width={480} className="st-card-photo" />
          <span className="st-card-name">{name}</span>
          <span className="st-card-stats">
            <span>
              <i>{t('pages.recap.play.card_hours')}</i>
              {num(hoursOf(actor.watch_s))}
            </span>
            <span>
              <i>{place ? t('pages.recap.play.card_here') : t('pages.recap.play.card_titles')}</i>
              {place ? `#${place.position} / ${place.of}` : num(actor.titles)}
            </span>
          </span>
          <span className="st-card-glare" />
          {rank === 1 && <Veil told={told} />}
        </div>
        <div className="st-card-face st-card-back">
          <span className="st-card-strip">{strip}</span>
          <span className="st-card-name">{name}</span>
          <CardFacts actor={actor} />
          {top && (
            <span className="st-card-top">
              <Picture id={top.image_item_id} width={120} className="st-card-top-img" />
              <span>
                <i>{t('pages.recap.play.card_top')}</i>
                {top.name}
              </span>
            </span>
          )}
          <span className="st-card-glare" />
        </div>
        <CardCover />
      </div>
    </button>
  );
}

/** The back every card in the story shows before it is turned: the pack's cards and the dealt ones alike. */
export const CardCover = () => (
  <div className="st-card-face st-card-cover">
    <span className="st-card-cover-ring">
      <img src="/assets/mark-dark.svg" alt="" className="st-card-cover-mark" />
    </span>
  </div>
);

/** On the card's back, and beside it on a wide screen. */
function CardFacts({ actor }: { actor: PlayedPerson }) {
  const facts: [label: string, value: string | null | undefined | false][] = [
    [t('pages.recap.play.card_first'), actor.first_day && dayMonth(parseDay(actor.first_day))],
    [t('pages.recap.play.card_titles_long'), num(actor.titles)],
    [t('pages.recap.play.card_days'), actor.days != null && num(actor.days)],
    [t('pages.recap.play.card_weeks'), !!actor.weeks_in_a_row && num(actor.weeks_in_a_row)],
  ];
  return (
    <dl className="st-facts">
      {facts.map(([label, value]) => value && (
        <div key={label}>
          <dt>{label}</dt>
          <dd>{value}</dd>
        </div>
      ))}
    </dl>
  );
}
