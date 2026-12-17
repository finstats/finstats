import { type KeyboardEvent, type PointerEvent, useEffect, useRef, useState } from 'react';
import { createPack, type Pack } from '@/recap/pack';
import { Accent, Art, Big, Eyebrow, Line, Slide, useScene, useSlide, useSteps, useStory, Words } from '@/recap/stage';
import type { PlayedPerson } from '@/recap/types';
import { periodOf, useYear } from '@/recap/year';
import { cn } from '@/finui/cn';
import { t, tNode } from '@/lib/i18n';
import { ActorCard, CardCover } from './actor';

const UNZIP_MS = 1300;
/** The soft ticks of a pack that unzips by itself, in ms: more and more of them. */
const CRACKLE = [0, 150, 300, 430, 550, 660, 760, 850, 930, 1000, 1070, 1140, 1200];
const DEAL_MS = 750;
/** How little of a slide is a tap, in px. */
const A_TAP = 8;

/** How far it has come: torn open, its cards rising out of the top while the pouch drops away beneath them, fanned out,
 *  ready for the first of them to be dealt, and dealing it. */
const STAGES = ['sealed', 'torn', 'rising', 'fanned', 'ready', 'dealing'] as const;
type Stage = (typeof STAGES)[number];

/**
 * The card pack (pack.ts draws the pouch) with five cards inside, which are the page's own and as large as the actor
 * cards. The front one is the first actor's card, face down. Going on moves it to where that card lies on its own slide,
 * laid out by then, which shows its own in the same frame: one becomes the other, and nothing can be seen changing.
 */
export function PackScene({ rank, actor }: { rank: number; actor: PlayedPerson }) {
  const { recap, voice } = useYear();
  const story = useStory();
  const { phase } = useSlide();
  const canvas = useRef<HTMLCanvasElement>(null), front = useRef<HTMLButtonElement>(null);
  const pack = useRef<Pack | null>(null);
  const finger = useRef<{ from: number; moved: number; ticked: number } | null>(null);
  const [flat, setFlat] = useState(false);
  const [stage, setStage] = useState<Stage>('sealed');
  const since = (then: Stage) => STAGES.indexOf(stage) >= STAGES.indexOf(then);

  function onOpen() {
    const later = (ms: number, then: Stage) => story.later(story.still ? 0 : ms, () => setStage(then));
    story.pulse(1);
    story.tick(2.6);
    setStage('torn');
    later(250, 'rising');
    later(1500, 'fanned');
    later(2500, 'ready');
  }
  useScene(() => {
    const print = {
      band: t('pages.recap.play.pack_band'),
      title: t('pages.recap.play.pack_print_title', { year: periodOf(recap) }),
      foot: t('pages.recap.play.pack_print_foot'),
    };
    pack.current = createPack(canvas.current!, { print, still: story.still, pace: story.pace, onOpen });
    if (!pack.current) return setFlat(true);
    return () => pack.current!.destroy();
  });
  useEffect(() => {
    if (stage === 'ready') story.hint();
  }, [stage]);

  async function deal(place: DOMRect) {
    const card = front.current!;
    setStage('dealing');
    story.tick(1.2);
    const move = card.animate(
      [{ transform: getComputedStyle(card).transform }, { transform: towards(card, place) }],
      { duration: story.still ? 1 : DEAL_MS, easing: 'cubic-bezier(.65,0,.25,1)', fill: 'forwards' },
    );
    await move.finished;
  }
  useSteps({ deal: stage === 'ready' ? deal : undefined });

  // Slide to tear: the strip follows the finger along the top; a tap tears it in one go.
  function onPointerDown(event: PointerEvent<HTMLDivElement>) {
    if (!pack.current || pack.current.opened) return;
    finger.current = { from: event.clientX, moved: 0, ticked: 0 };
    event.currentTarget.setPointerCapture(event.pointerId);
  }
  function onPointerMove(event: PointerEvent) {
    if (!pack.current) return;
    const box = event.currentTarget.getBoundingClientRect();
    pack.current.lean((event.clientX - box.left) / box.width - 0.5, (event.clientY - box.top) / box.height - 0.5);
    const slid = finger.current;
    if (!slid || pack.current.opened) return;
    slid.moved = Math.max(slid.moved, Math.abs(event.clientX - slid.from));
    const share = Math.max(0, event.clientX - slid.from) / (box.width * 0.55);
    pack.current.tearTo(share);
    // The foil crackles as it goes: a soft tick every little way.
    if (Math.abs(share - slid.ticked) > 0.12) {
      slid.ticked = share;
      story.tick(0.8);
    }
  }
  function onPointerUp() {
    const slid = finger.current;
    finger.current = null;
    if (!slid || pack.current!.opened) return;
    if (slid.moved >= A_TAP) return pack.current!.release();
    pack.current!.unzip(UNZIP_MS);
    CRACKLE.forEach((ms, i) => story.later(ms, () => story.tick(0.7 + i * 0.05)));
  }
  const openFlat = () => { if (flat && stage === 'sealed') onOpen(); };
  function onKeyDown(event: KeyboardEvent) {
    if (event.key !== 'Enter') return;
    pack.current?.unzip(UNZIP_MS);
    openFlat();
  }

  const { people_count, people } = recap.play!;
  const actors = <Accent>{t('pages.recap.play.actors_n', { count: people_count || people.length })}</Accent>;
  return (
    <Slide className="st-split">
      <Art>
        <div
          className={cn('st-pack3d st-in', flat && 'is-flat', since('torn') && 'is-sparking')}
          data-tap="1"
          role="button"
          tabIndex={0}
          aria-label={t('pages.recap.play.pack_aria')}
          onPointerDown={onPointerDown}
          onPointerMove={onPointerMove}
          onPointerUp={onPointerUp}
          onPointerCancel={onPointerUp}
          onClick={openFlat}
          onKeyDown={onKeyDown}
        >
          <div
            className={cn(
              'st-fan',
              since('rising') && 'is-rising',
              since('fanned') && 'is-fanned',
              since('dealing') && 'is-dealing',
            )}
            aria-hidden="true"
          >
            {[-2, -1, 1, 2].map((place, i) => (
              <div key={place} className="st-card-holder st-fan-card" style={{ '--k': place, '--i': i + 1 }}>
                <div className="st-card is-covered"><CardCover /></div>
              </div>
            ))}
            {phase !== 'handed' && (
              <ActorCard
                ref={front}
                className="st-fan-card is-hero"
                style={{ '--k': 0, '--i': 0 }}
                rank={rank}
                actor={actor}
                face="cover"
                told={false}
                tabIndex={-1}
              />
            )}
          </div>
          {!flat && <canvas ref={canvas} className="st-pack-canvas" aria-hidden="true" />}
          <Sparks />
        </div>
      </Art>
      <Words>
        <Eyebrow>{t('pages.recap.play.pack_eyebrow')}</Eyebrow>
        <Big>{tNode(`pages.recap.play.pack_big.${voice.form}`, { name: voice.who, actors })}</Big>
        <Line>{since('torn') ? t('pages.recap.play.pack_open') : t('pages.recap.play.pack_say')}</Line>
      </Words>
    </Slide>
  );
}

/** How far `card` is from `place`, as a transform of the spot it has without the fan's turn. Both are as large, and a card
 *  turns about its middle, so the middles are what has to meet. */
function towards(card: HTMLElement, place: DOMRect): string {
  const now = card.getBoundingClientRect(), turned = new DOMMatrix(getComputedStyle(card).transform);
  const x = place.left + place.width / 2 - (now.left + now.width / 2 - turned.e);
  const y = place.top + place.height / 2 - (now.top + now.height / 2 - turned.f);
  return `translate(${x}px, ${y}px)`;
}

/** Thrown up from the top as the strip comes away. */
const Sparks = () => (
  <span className="st-pack-sparks" aria-hidden="true">
    {Array.from({ length: 16 }, (_, i) => (
      <i key={i} style={{ '--a': `${-160 + i * 9 + (i % 3) * 4}deg`, '--r': 0.6 + ((i * 37) % 10) / 14, '--i': i }} />
    ))}
  </span>
);
