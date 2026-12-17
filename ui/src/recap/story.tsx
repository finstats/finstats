// The recap as a story ("Play your year"): the year played full screen, one idea at a time, over a moving backdrop
// (backdrop.ts) and the year's own theme songs (sound.ts). Nothing moves on by itself: a tap on the right of the screen
// (or →, a swipe, a click, the space bar) goes on, the left goes back. Each slide is a small scene (scenes/, in the order
// running-order.tsx puts them): what it shows, its colours and mood, and the title whose theme plays under it. On a phone
// it fills the screen like a story; on a wide screen the same scenes are laid out wide, the picture beside the words, with
// arrows at the edges.

import { type PointerEvent, type ReactNode, type RefObject, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { createPortal, flushSync } from 'react-dom';
import { Icon } from '@/components/ui/icon';
import { Slider } from '@/components/ui/slider';
import { cn } from '@/finui/cn';
import { stillMotion, usePresence } from '@/finui/use-overlay';
import { type DialogProps, openDialog } from '@/lib/dialogs';
import { pct } from '@/lib/format';
import { useListener } from '@/lib/hooks';
import { t } from '@/lib/i18n';
import { openLayer } from '@/lib/router';
import { useShared } from '@/lib/store';
import { type Backdrop, createBackdrop } from './backdrop';
import { createPace } from './pace';
import { slidesOf } from './running-order';
import { createSound, type Sound } from './sound';
import { Equalizer, type Phase, SlideProvider, type StoryApi, StoryProvider } from './stage';
import { periodOf, useYear, type Year, YearProvider } from './year';

/** How long it takes to fade away, as app.css has it. */
const CLOSE_MS = 300;
/** How long a slide that is left stays: one that handed its card over a moment under the next, so nothing blinks between. */
const LEAVING_MS: Partial<Record<Phase, number>> = { left: 650, handed: 400 };
const HINT_MS = 4500;
/** How lively the backdrop is on a slide that does not say. */
const CALM = 0.3;

/** Plays a year full screen. Call it from a click: a browser lets sound start only from a person's action, so it is made
 *  here, before anything is drawn. Back closes the story and stays on the page under it; another page closes it too. */
export function playStory(year: Year): void {
  const sound = createSound();
  openDialog((dialog) => <Story {...dialog} year={year} sound={sound} />);
}

function Story({ open, onClose, year, sound }: DialogProps & { year: Year; sound: Sound }) {
  const { shown, leaving } = usePresence(open ? year : null, CLOSE_MS);
  return shown && createPortal(
    <YearProvider value={shown}>
      <Player leaving={leaving} onClose={onClose} sound={sound} />
    </YearProvider>,
    document.body,
  );
}

/** A slide there is now: the one on screen, one on its way out, or one laid out to be dealt into. */
interface Shown { id: number; at: number; phase: Phase; dealt: boolean }

function Player({ leaving, onClose, sound }: { leaving: boolean; onClose: () => void; sound: Sound }) {
  const year = useYear();
  const root = useRef<HTMLDivElement>(null), canvas = useRef<HTMLCanvasElement>(null);
  const [slides] = useState(() => slidesOf(year, { onAgain: () => go(0), onClose }));
  const [shown, setShown] = useState<Shown[]>([]);
  const [hinted, setHinted] = useState(false);
  const [drawn, setDrawn] = useState(true);

  // What outlives a drawing. `at` is the slide on screen; `dealing`: a card is on its way to the next one.
  const now = useRef({ playing: false, at: -1, ids: 0, dealing: false, timers: new Set<number>() }).current;
  const backdrop = useRef<Backdrop | null>(null);
  const [story] = useState((): StoryApi => ({
    pace: createPace(),
    still: stillMotion(),
    steps: { current: null },
    landing: { current: null },
    music: sound.set,
    tick: sound.tick,
    pulse: (energy = 0.8) => backdrop.current?.pulse(energy),
    turnTo: (theme) => {
      const { mode, energy = CALM } = slides[now.at]!;
      backdrop.current?.set(mode, theme, { ms: 900, energy });
    },
    hint: () => setHinted(true),
    later: (ms, fn) => {
      const timer = window.setTimeout(() => {
        now.timers.delete(timer);
        fn();
      }, ms);
      now.timers.add(timer);
    },
  }));
  function forgetTimers() {
    for (const timer of now.timers) clearTimeout(timer);
    now.timers.clear();
  }

  /** Turns to slide `to`. `dealt`: it is laid out already, with the card of the one before in its place, and appears at
   *  once. */
  function go(to: number, dealt = false) {
    const slide = slides[to];
    if (!now.playing || !slide || to === now.at) return;
    forgetTimers();
    now.at = to;
    story.pace.ease();
    backdrop.current?.set(slide.mode, slide.theme, { energy: slide.energy ?? CALM });
    sound.set(slide.track);
    setHinted(false);
    const arriving: Shown = { id: dealt ? now.ids : ++now.ids, at: to, phase: 'on', dealt };
    const left = (each: Shown): Shown => (each.phase === 'on' ? { ...each, phase: dealt ? 'handed' : 'left' } : each);
    setShown((all) => [...all.filter((each) => each.phase !== 'staged').map(left), arriving]);
  }

  // A scene with steps of its own (the years) takes the step first. One that deals its card into the next slide (the pack)
  // does so, and that slide is shown with the card already in its place. Nothing else is done while it is on its way.
  function forward() {
    const { current: steps } = story.steps;
    if (now.dealing || steps?.next?.()) return;
    if (!steps?.deal) return go(now.at + 1);
    now.dealing = true;
    setHinted(false);
    const staged: Shown = { id: ++now.ids, at: now.at + 1, phase: 'staged', dealt: true };
    flushSync(() => setShown((all) => [...all, staged]));
    void steps.deal(story.landing.current!.getBoundingClientRect()).then(() => {
      now.dealing = false;
      go(staged.at, true);
    });
  }
  function back() {
    if (!now.dealing && !story.steps.current?.back?.()) go(now.at - 1);
  }

  useLayoutEffect(() => {
    if (leaving) return;
    const release = takeOver(root.current!);
    const dropLayer = openLayer(onClose);
    backdrop.current = createBackdrop(canvas.current!, story);
    setDrawn(!!backdrop.current);

    // A story nobody sees is not heard either, and draws nothing.
    const onVisible = () => {
      sound.setAway(document.hidden);
      if (document.hidden) return backdrop.current?.pause();
      story.pace.ease();
      backdrop.current?.resume();
    };
    document.addEventListener('visibilitychange', onVisible);
    now.playing = true;
    go(0);
    return () => {
      now.playing = false;
      dropLayer();
      forgetTimers();
      document.removeEventListener('visibilitychange', onVisible);
      sound.destroy();
      backdrop.current?.destroy();
      release();
    };
  }, [leaving]);

  useListener(document, 'keydown', (event) => {
    // The volume answers its own arrows, and the browser its own keys.
    if (leaving || event.defaultPrevented || event.ctrlKey || event.metaKey || event.altKey) return;
    const { key } = event;
    const onControl = event.target instanceof Element && event.target.closest('button, a');
    if (key === 'Escape') {
      event.preventDefault();
      if (!story.steps.current?.close?.()) onClose();
    } else if (key === 'ArrowRight' || key === 'PageDown' || (key === ' ' && !onControl)) {
      event.preventDefault();
      forward();
    } else if (key === 'ArrowLeft' || key === 'PageUp') back();
    else if (key === 'm' || key === 'M') sound.toggleMute();
  });

  const current = shown.find((each) => each.phase === 'on');
  const slide = current && slides[current.at], last = current?.at === slides.length - 1;

  // How to go on, said quietly once the slide has had its moment; never on the last one.
  useEffect(() => {
    if (!slide || last || slide.hintAfter === null) return;
    const timer = setTimeout(() => setHinted(true), slide.hintAfter ?? HINT_MS);
    return () => clearTimeout(timer);
  }, [current?.id]);

  return (
    <div
      ref={root}
      className={cn('st', !drawn && 'no-gl', leaving && 'is-closing')}
      role="dialog"
      aria-modal="true"
      tabIndex={-1}
      aria-label={t('pages.recap.play.story_aria', { year: periodOf(year.recap) })}
      data-slide={slide?.key}
      // No picture is dragged out by the browser: a slide across a poster belongs to the story's own gestures.
      onDragStart={(event) => event.preventDefault()}
    >
      <canvas ref={canvas} className="st-bg" aria-hidden="true" />
      <div className="st-frame">
        <header className="st-top">
          <div className="st-bar">
            <button type="button" className="st-icon-btn" aria-label={t('pages.recap.play.close_story')} onClick={onClose}>
              <Icon name="x" size={18} />
            </button>
            <NowPlaying sound={sound} />
            <span className="st-bar-end">
              <Volume sound={sound} story={root} />
            </span>
          </div>
        </header>
        <Taps onForward={forward} onBack={back}>
          <StoryProvider value={story}>
            {shown.map((each) => (
              <Slot
                key={each.id}
                phase={each.phase}
                dealt={each.dealt}
                onGone={() => setShown((all) => all.filter((other) => other.id !== each.id))}
              >
                {slides[each.at]!.scene}
              </Slot>
            ))}
          </StoryProvider>
        </Taps>
      </div>
      <button
        type="button"
        className="st-edge st-edge-prev"
        aria-label={t('pages.recap.play.prev')}
        disabled={!current?.at}
        onClick={back}
      >
        <Icon name="chevronLeft" size={26} />
      </button>
      <button
        type="button"
        className="st-edge st-edge-next"
        aria-label={t('pages.recap.play.next')}
        disabled={last}
        onClick={forward}
      >
        <Icon name="chevronRight" size={26} />
      </button>
      <p className={cn('st-next-hint', hinted && 'is-shown')} aria-hidden="true">
        {matchMedia('(pointer: coarse)').matches ? t('pages.recap.play.hint_tap') : t('pages.recap.play.hint_click')}
        <Icon name="chevronRight" size={14} />
      </p>
    </div>
  );
}

/** Gives `story` the whole window and the keyboard: the page behind is out of reach, so Tab stays in the story and nothing
 *  is typed under it. Answers how to give it all back. */
function takeOver(story: HTMLElement): () => void {
  const before = document.activeElement;
  const behind = [...document.body.children].filter((el): el is HTMLElement => el instanceof HTMLElement && el !== story && !el.inert);
  const { overflow } = document.body.style;
  for (const el of behind) el.inert = true;
  document.body.style.overflow = 'hidden';
  // The story itself has the keyboard (space goes on); a focused button would take space as its own click.
  story.focus({ preventScroll: true });
  return () => {
    document.body.style.overflow = overflow;
    for (const el of behind) el.inert = false;
    if (before instanceof HTMLElement) before.focus();
  };
}

/** One slide, from its arrival until it is gone. */
function Slot({ phase, dealt, onGone, children }: Omit<Shown, 'id' | 'at'> & { onGone: () => void; children: ReactNode }) {
  useLayoutEffect(() => {
    const ms = LEAVING_MS[phase];
    if (!ms) return;
    const timer = setTimeout(onGone, ms);
    return () => clearTimeout(timer);
  }, [phase]);
  return <SlideProvider value={useMemo(() => ({ phase, dealt }), [phase, dealt])}>{children}</SlideProvider>;
}

/** A swipe or a tap that counts as one, in px. */
const SWIPE = 50;

/** Touch and mouse: a tap on the left goes back, elsewhere on; a swipe goes either way. */
function Taps({ onForward, onBack, children }: { onForward: () => void; onBack: () => void; children: ReactNode }) {
  const down = useRef<{ x: number; y: number } | null>(null);

  function onPointerDown(event: PointerEvent) {
    if ((event.target as Element).closest('[data-tap], a, button')) return;
    down.current = { x: event.clientX, y: event.clientY };
  }
  function onPointerUp(event: PointerEvent) {
    const from = down.current;
    down.current = null;
    if (!from) return;
    const x = event.clientX - from.x, y = event.clientY - from.y;
    const along = Math.abs(y) > SWIPE && Math.abs(y) > Math.abs(x) ? y : x;
    if (Math.abs(along) > SWIPE) return along < 0 ? onForward() : onBack();
    const box = event.currentTarget.getBoundingClientRect();
    if (event.clientX - box.left < box.width * 0.3) onBack(); else onForward();
  }

  return (
    <div
      className="st-slides"
      onPointerDown={onPointerDown}
      onPointerUp={onPointerUp}
      onPointerCancel={() => { down.current = null; }}
    >
      {children}
    </div>
  );
}

/** The song that plays, or FinStats' mark under the pad. */
function NowPlaying({ sound }: { sound: Sound }) {
  const { track, muted } = useShared(sound.heard);
  return (
    <div className="st-chip-now" aria-live="polite">
      {track ? (
        <span key={track.id} className={cn('st-chip-track', !muted && 'is-playing')}>
          <Equalizer />
          <b>{track.name}</b>
          <span>{` · ${t('pages.recap.play.theme')}`}</span>
        </span>
      ) : <img className="st-chip-mark" src="/assets/mark-dark.svg" alt="FinStats" />}
    </div>
  );
}

/** The mute button, and beside it the volume, out while a pointer is on it (app.css). */
function Volume({ sound, story }: { sound: Sound; story: RefObject<HTMLElement | null> }) {
  const { muted, volume } = useShared(sound.heard);
  // After a drag the keyboard is the story's again: the arrows turn slides, not the volume. Tab reaches it for the keys.
  const giveKeysBack = (event: PointerEvent) => {
    if ((event.target as Element).closest('.fui-slider')) story.current!.focus({ preventScroll: true });
  };
  return (
    <span className="st-vol" onPointerUp={giveKeysBack}>
      <button
        type="button"
        className="st-icon-btn"
        aria-label={muted ? t('pages.recap.play.unmute') : t('pages.recap.play.mute')}
        onClick={sound.toggleMute}
      >
        <Icon name={muted ? 'volumeOff' : 'volumeUp'} size={18} />
      </button>
      <Slider
        label={t('pages.recap.play.volume')}
        step={5}
        value={muted ? 0 : Math.round(volume * 100)}
        hideLabel
        format={(value) => pct(value / 100)}
        onChange={(value) => sound.setVolume(value / 100)}
      />
    </span>
  );
}
