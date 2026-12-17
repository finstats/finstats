// What the story's scenes stand on: the slide each of them is, what a scene can ask of the story around it (its music, its
// light, its timers), and the pieces most of them are made of. The story itself is story.tsx, its scenes are in scenes/.

import {
  createContext, type CSSProperties, type ReactNode, type RefObject, useContext, useEffect, useLayoutEffect, useRef, useState,
} from 'react';
import { Icon } from '@/components/ui/icon';
import { cn } from '@/finui/cn';
import type { IconName } from '@/finui/icons';
import { imgItem } from '@/lib/api';
import type { Theme } from './backdrop';
import type { Pace } from './pace';
import { useTurns } from './reveal';
import type { Track } from './sound';
import type { TitleRef } from './types';

// ---------------------------------------------------------------- the story around a scene

/** A scene with steps of its own answers a key or a tap before the story does; true is "that was mine". */
export interface Steps {
  next?: () => boolean;
  back?: () => boolean;
  /** Esc. */
  close?: () => boolean;
  /** Moves the card it holds to `place`, where the next slide has the same one. Only once it can. */
  deal?: (place: DOMRect) => Promise<void>;
}

export interface StoryApi {
  /** Plays a title's theme song; null is the pad. */
  music(track: Track | null): void;
  tick(level?: number): void;
  /** A moment of more light from the backdrop. */
  pulse(energy?: number): void;
  /** Turns the backdrop to other colours. */
  turnTo(theme: Theme): void;
  /** Says how to go on now, rather than in a while. */
  hint(): void;
  /** Calls `fn` in `ms`, unless the slide has been left by then. */
  later(ms: number, fn: () => void): void;
  pace: Pace;
  /** This person wants things still. */
  still: boolean;
  steps: RefObject<Steps | null>;
  /** Where the slide being dealt into has its card. */
  landing: RefObject<HTMLButtonElement | null>;
}

const Story = createContext<StoryApi | null>(null);
export const StoryProvider = Story.Provider;
export const useStory = (): StoryApi => useContext(Story)!;

// ---------------------------------------------------------------- the slide

/** `staged`: laid out but unseen, so the slide before it can measure where to deal its card. `on`: the one on screen.
 *  `left`: on its way out. `handed`: the same, quietly: its card is already on the next one. */
export type Phase = 'staged' | 'on' | 'left' | 'handed';
/** `dealt`: the slide before handed its card over, so this one is there at once and its card face down in its place. */
interface Place { phase: Phase; dealt: boolean }

const OnSlide = createContext<Place>({ phase: 'on', dealt: false });
export const SlideProvider = OnSlide.Provider;
export const useSlide = () => useContext(OnSlide);

const PHASES: Record<Phase, string> = { staged: 'is-staged is-in', on: '', left: 'is-out', handed: 'is-out-quiet' };

/** The whole of a scene. What is `st-in` inside comes in one after the other. */
export function Slide({ className, children }: { className: string; children: ReactNode }) {
  const { phase, dealt } = useSlide();
  const slide = useRef<HTMLDivElement>(null);
  const [arrived, setArrived] = useState(false);
  useTurns(slide, '.st-in', '--d', !dealt);

  // Two frames on: drawn once as it is before it comes, so there is something to come from.
  useLayoutEffect(() => {
    if (phase !== 'on') return;
    let frame = requestAnimationFrame(() => { frame = requestAnimationFrame(() => setArrived(true)); });
    return () => cancelAnimationFrame(frame);
  }, [phase]);

  return (
    <div
      ref={slide}
      className={cn(
        'st-slide',
        className,
        PHASES[phase],
        phase === 'on' && arrived && 'is-in',
        phase !== 'staged' && dealt && 'is-seamless',
      )}
    >
      {children}
    </div>
  );
}

/** Plays the scene as its slide comes on. What `play` answers undoes it as the slide is left. */
export function useScene(play: () => void | (() => void)): void {
  const { phase } = useSlide();
  useLayoutEffect(() => (phase === 'on' ? play() : undefined), [phase === 'on']);
}

/** The scene's own steps, while its slide is on. */
export function useSteps(steps: Steps): void {
  const { phase } = useSlide();
  const { steps: current } = useStory();
  useLayoutEffect(() => {
    if (phase !== 'on') return;
    current.current = steps;
    return () => { if (current.current === steps) current.current = null; };
  });
}

/** A number on its way from one to another over `ms`, quick at first; it stands at `from` until it is `going`. `share` is how
 *  much of the time has gone. */
export function useRoll({ from, to, ms, going = true }: { from: number; to: number; ms: number; going?: boolean }) {
  const { still } = useStory();
  const [share, setShare] = useState(0);
  useEffect(() => {
    if (!going) return;
    if (still) return setShare(1);
    const start = performance.now();
    const step = (now: number) => {
      const k = Math.max(0, Math.min(1, (now - start) / ms));
      setShare(k);
      if (k < 1) frame = requestAnimationFrame(step);
    };
    let frame = requestAnimationFrame(step);
    return () => cancelAnimationFrame(frame);
  }, [going]);
  return { value: from + (to - from) * (1 - (1 - share) ** 3), share };
}

// ---------------------------------------------------------------- the pieces

interface TextProps { className?: string; children: ReactNode }

export const Eyebrow = ({ children }: TextProps) => <p className="st-eyebrow st-in">{children}</p>;
export const Big = ({ children }: TextProps) => <h2 className="st-big st-in">{children}</h2>;
export const Line = ({ children }: TextProps) => <p className="st-line st-in">{children}</p>;
/** The word of a headline in the slide's own light. */
export const Accent = ({ children }: TextProps) => <em className="st-ac">{children}</em>;

/** The picture's half of a slide. */
export const Art = ({ children }: TextProps) => <div className="st-art">{children}</div>;
/** The words' half. */
export const Words = ({ className, children }: TextProps) => <div className={cn('st-words', className)}>{children}</div>;

export const Chip = ({ icon, children }: TextProps & { icon: IconName }) => (
  <p className="st-chip st-in">
    <Icon name={icon} size={14} />
    {children}
  </p>
);

/** Something in the story to press. `data-tap`: a press on it is not a tap that goes on. */
export function Pill({ icon, className, onClick, children }: TextProps & { icon: IconName; onClick: () => void }) {
  return (
    <button type="button" className={cn('st-pill', className)} data-tap="1" onClick={onClick}>
      <Icon name={icon} size={15} />
      {children}
    </button>
  );
}

/** A name that leads to its page, and out of the story. */
export const NameLink = ({ href, children }: { href: string; children: ReactNode }) => (
  <a href={href} className="st-name" data-tap="1">{children}</a>
);

export interface PictureProps {
  /** The title's or the person's id; without one, or when it fails to load, a quiet frame. */
  id: string | null | undefined;
  /** The width asked for, in px. */
  width: number;
  className: string;
  alt?: string;
  style?: CSSProperties;
  ref?: RefObject<HTMLElement | null>;
}

export function Picture({ id, width, className, alt = '', style, ref }: PictureProps) {
  const [failed, setFailed] = useState(false);
  if (!id || failed) {
    return (
      <span ref={ref} className={cn(className, 'is-empty')} style={style}>
        <Icon name="film" size={28} />
      </span>
    );
  }
  return (
    <img
      ref={ref as RefObject<HTMLImageElement | null>}
      className={className}
      src={imgItem(id, width)}
      alt={alt}
      decoding="async"
      draggable={false}
      style={style}
      onError={() => setFailed(true)}
    />
  );
}

/** A #1 kept dark until it is told: a dark face with a question mark and a breathing rim of the slide's light. */
export const Veil = ({ told }: { told: boolean }) => (
  <span className={cn('st-veil', told && 'is-revealed')} aria-hidden="true">?</span>
);

/** The flash of light a #1 is told with. */
export const Burst = ({ told }: { told: boolean }) => <span className={cn('st-burst', told && 'go')} aria-hidden="true" />;

/** The bars that dance while a song plays. */
export const Equalizer = () => (
  <span className="st-eq" aria-hidden="true">
    <i />
    <i />
    <i />
  </span>
);

/** A title as the sound knows it: its theme song is asked for by its id (a show's, never an episode's). */
export function trackOf(title: TitleRef | null | undefined): Track | null {
  const id = title?.image_item_id || title?.id;
  return id ? { id, name: title!.name ?? '' } : null;
}
