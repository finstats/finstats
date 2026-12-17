// The story's sound. Most slides play a title of the year's own theme song (a show's opening, a film's theme: what
// Jellyfin keeps beside it, its "theme songs"); the ones between them (the opening, a question before an answer, the
// end) and every title without one play a quiet pad made here, the way a film has a score under its scenes.
//
// A theme song comes through FinStats (`GET /api/theme/item/{id}`), same origin, so the page's own policy plays it and
// Jellyfin's key never reaches the browser. It plays in an <audio> element routed into the same Web Audio graph as the
// pad, so one gain sets how loud both are and a change of song fades rather than cuts. Theme songs are short: one loops
// while its slide wants it. Nothing is asked for until the story starts.

import { isJellyfinId } from '@/lib/ids';
import { type Shared, shared, store } from '@/lib/store';

const MUTE_KEY = 'finstats.recap.muted';
const VOLUME_KEY = 'finstats.recap.volume';
/** Where a title's theme song is asked for. */
const themeUrl = (id: string) => `/api/theme/item/${encodeURIComponent(id)}`;
/** How loud a theme song plays under the story, beside the pad's own level. */
const SONG_LEVEL = 0.8;

/** A title whose theme song is wanted. */
export interface Track { id: string; name: string }

/** What is heard, for the story's bar. */
export interface Heard {
  /** The song that plays; null is the pad. */
  track: Track | null;
  muted: boolean;
  /** 0 to 1, as the slider says it. Never 0, which is muted instead, so unmuting has a level to go back to. */
  volume: number;
}

export interface Sound {
  heard: Shared<Heard>;
  /** Plays a title's theme song, the pad (`null`), or keeps what plays (`'keep'`). */
  set(track: Track | null | 'keep'): void;
  /** A short soft click; `level` 1 is a light one, higher is a firmer, lower one (a poster picked). */
  tick(level?: number): void;
  /** How loud, 0 to 1. Nothing is muted, and anything above it is not. */
  setVolume(volume: number): void;
  toggleMute(): void;
  /** The tab hidden (`true`) or seen again: a story nobody sees is not heard either. */
  setAway(away: boolean): void;
  destroy(): void;
}

// ---------------------------------------------------------------- the pad
// Four chords, a slow filter, a soft pulse: a few oscillators and nothing recorded.

const CHORDS = [[57, 60, 64, 69], [53, 57, 60, 65], [48, 52, 55, 60], [55, 59, 62, 67]];
const CHORD_MS = 5700;
/** The pad breathes with the slide, 84 times a minute. */
const BEAT_MS = 60000 / 84;
const PAD_LEVEL = 0.55;
/** The frequency of a key on a keyboard, as MIDI numbers them. */
const pitchOf = (key: number) => 440 * 2 ** ((key - 69) / 12);

function oscillator(context: AudioContext, type: OscillatorType, frequency?: number): OscillatorNode {
  const made = context.createOscillator();
  made.type = type;
  if (frequency) made.frequency.value = frequency;
  made.start();
  return made;
}
function gain(context: AudioContext, level: number): GainNode {
  const made = context.createGain();
  made.gain.value = level;
  return made;
}

function makePad(context: AudioContext, out: AudioNode) {
  const bus = gain(context, 0);
  bus.connect(out);
  const filter = context.createBiquadFilter();
  filter.type = 'lowpass';
  filter.frequency.value = 900;
  filter.Q.value = 0.7;
  filter.connect(bus);
  const drift = oscillator(context, 'sine', 0.07);
  drift.connect(gain(context, 500)).connect(filter.frequency);

  /** Four voices of two saws each, a little out of tune with one another. */
  const voices = [0, 1, 2, 3].map(() => {
    const voice = gain(context, 0.09);
    voice.connect(filter);
    return [-6, 6].map((cents) => {
      const saw = oscillator(context, 'sawtooth');
      saw.detune.value = cents;
      saw.connect(voice);
      return saw;
    });
  });
  const sub = oscillator(context, 'sine');
  sub.connect(gain(context, 0.16)).connect(bus);
  const beat = gain(context, 0);
  const kick = oscillator(context, 'sine', 52);
  kick.connect(beat).connect(bus);

  let chord = 0;
  let turning: ReturnType<typeof setInterval> | undefined, beating: ReturnType<typeof setInterval> | undefined;

  function playChord() {
    const keys = CHORDS[chord]!, now = context.currentTime;
    keys.forEach((key, i) => voices[i]!.forEach((saw) => saw.frequency.setTargetAtTime(pitchOf(key), now, 0.6)));
    sub.frequency.setTargetAtTime(pitchOf(keys[0]! - 12), now, 0.6);
  }
  playChord();
  function nextChord() {
    chord = (chord + 1) % CHORDS.length;
    playChord();
  }
  function playBeat() {
    const now = context.currentTime;
    beat.gain.cancelScheduledValues(now);
    beat.gain.setValueAtTime(0.0001, now);
    beat.gain.exponentialRampToValueAtTime(0.22, now + 0.015);
    beat.gain.exponentialRampToValueAtTime(0.0001, now + 0.32);
  }
  function fade(to: number, over: number) {
    bus.gain.cancelScheduledValues(context.currentTime);
    bus.gain.setTargetAtTime(to, context.currentTime, over);
  }
  function off() {
    fade(0, 0.35);
    clearInterval(turning);
    clearInterval(beating);
    turning = beating = undefined;
  }

  return {
    on() {
      fade(PAD_LEVEL, 0.5);
      turning ??= setInterval(nextChord, CHORD_MS);
      beating ??= setInterval(playBeat, BEAT_MS);
    },
    off,
    stop() {
      off();
      for (const each of [drift, sub, kick, ...voices.flat()]) each.stop();
    },
  };
}

// ---------------------------------------------------------------- the click
// A dial's detent: the countdown's glance landing on a poster. The same click each time, at one of six pitches and speeds
// (never the one just played) with a little jitter on top, so a run of them never sounds like one sound repeated.

/** The variants, 1 being the plain one. Higher ones are quicker, as a smaller thing ticks. */
const TICKS = [[0.82, 0.8], [0.9, 0.9], [1, 1], [1.08, 1.12], [1.18, 1.25], [1.3, 1.4]] as const;

function makeTicker(context: AudioContext, out: AudioNode) {
  let last = -1;
  return (level: number) => {
    let i;
    do i = Math.floor(Math.random() * TICKS.length); while (i === last);
    last = i;
    const [higher, quicker] = TICKS[i]!;
    const now = context.currentTime;
    const pitch = (2400 / Math.sqrt(level)) * higher * (1 + (Math.random() - 0.5) * 0.06);
    const fall = (0.03 / quicker) * (1 + level * 0.15), over = (0.035 + 0.02 * level) / quicker;

    const blip = context.createOscillator(), loudness = context.createGain(), filter = context.createBiquadFilter();
    blip.type = 'triangle';
    blip.frequency.setValueAtTime(pitch, now);
    blip.frequency.exponentialRampToValueAtTime(pitch * 0.45, now + fall);
    filter.type = 'bandpass';
    filter.frequency.value = pitch * 0.8;
    filter.Q.value = 0.7;
    // Loud enough to sit beside a theme song; still a click, over in a few hundredths.
    loudness.gain.setValueAtTime(0.0001, now);
    loudness.gain.exponentialRampToValueAtTime(Math.min(0.7, 0.24 * level * (0.85 + Math.random() * 0.3)), now + 0.002);
    loudness.gain.exponentialRampToValueAtTime(0.0001, now + over);
    blip.connect(filter).connect(loudness).connect(out);
    blip.start(now);
    blip.stop(now + over + 0.05);
  };
}

// ---------------------------------------------------------------- the player

/** What plays where the browser has Web Audio. Without it there are the theme songs alone. */
function makeMixer(audio: HTMLAudioElement, level: number) {
  if (!window.AudioContext) return null;
  const context = new AudioContext();
  const master = gain(context, level), song = gain(context, 0);
  master.connect(context.destination);
  context.createMediaElementSource(audio).connect(song).connect(master);
  // From the click that starts the story: a browser lets sound start only from a person's action.
  if (context.state === 'suspended') void context.resume();
  return { context, master, song, pad: makePad(context, master), tick: makeTicker(context, master) };
}

/** The story's sound, made once, in the click that starts the story. */
export function createSound(): Sound {
  const keptVolume = Number(store.get(VOLUME_KEY));
  let muted = store.get(MUTE_KEY) === '1';
  let volume = keptVolume > 0 && keptVolume <= 1 ? keptVolume : 1;
  // An ear hears loudness by ratio: squared, the middle of the slider sounds like about half.
  const level = () => (muted ? 0 : volume * volume);

  const audio = new Audio();   // one element for the whole story, its own gain for the fades
  audio.loop = true;
  audio.preload = 'auto';
  const mixer = makeMixer(audio, level());
  if (!mixer) audio.volume = SONG_LEVEL * level();

  /** The title the story wants now; null is the pad. */
  let wanted: Track | null = null;
  let playing = false, away = false;
  /** Titles found to have no theme song: the pad plays for them at once. */
  const silent = new Set<string>();
  const song = () => (wanted && !silent.has(wanted.id) ? wanted : null);

  const heard = shared<Heard>({ track: null, muted, volume });
  const tell = () => heard.set({ track: playing ? wanted : null, muted, volume });

  function fadeSong(to: number, seconds: number) {
    if (!mixer) return;
    const { currentTime } = mixer.context;
    mixer.song.gain.cancelScheduledValues(currentTime);
    mixer.song.gain.setTargetAtTime(to, currentTime, seconds / 3);
  }
  const padOn = () => { if (!muted) mixer?.pad.on(); };

  audio.addEventListener('playing', () => {
    // A song that was still on its way when its slide was left: the pad has the stage, and keeps it.
    if (away || !song()) return audio.pause();
    playing = true;
    mixer?.pad.off();
    fadeSong(SONG_LEVEL, 0.4);
    tell();
  });
  audio.addEventListener('pause', () => {
    playing = false;
    tell();
  });
  audio.addEventListener('error', () => {
    // No theme song (404), or one the browser cannot play: the pad, and never asked for again.
    if (wanted) silent.add(wanted.id);
    playing = false;
    padOn();
    tell();
  });

  function stopSong() {
    fadeSong(0, 0.3);
    const was = audio.src;
    setTimeout(() => { if (audio.src === was && !song()) audio.pause(); }, 350);
    playing = false;
  }
  function playSong(track: Track) {
    fadeSong(0, 0.25);
    audio.src = themeUrl(track.id);
    goOn();
  }
  /** Lets the song sound, unless something keeps it quiet. */
  function goOn() {
    if (!muted && !away && song()) audio.play().catch(() => {});
  }

  /** After a change of `muted` or `volume`: kept, heard and told. A song paused by muting goes on where it was. */
  function applied(wasMuted: boolean) {
    store.set(MUTE_KEY, muted ? '1' : '0');
    store.set(VOLUME_KEY, String(volume));
    if (mixer) mixer.master.gain.setTargetAtTime(level(), mixer.context.currentTime, wasMuted === muted ? 0.03 : 0.1);
    else audio.volume = SONG_LEVEL * level();

    if (muted && !wasMuted) {
      audio.pause();
      mixer?.pad.off();
    } else if (!muted && wasMuted) {
      if (song()) goOn(); else padOn();
    }
    tell();
  }

  return {
    heard,
    set(track) {
      if (track === 'keep') return;
      const next = isJellyfinId(track?.id) ? track : null;
      if (next && next.id === wanted?.id) return;
      wanted = next;
      if (next && song()) {
        playSong(next);
      } else {
        stopSong();
        padOn();
      }
      tell();
    },
    tick(tickLevel = 1) {
      if (mixer && !muted && mixer.context.state === 'running') mixer.tick(tickLevel);
    },
    setVolume(to) {
      const was = muted;
      muted = !(to > 0);
      if (!muted) volume = Math.min(1, to);
      applied(was);
    },
    toggleMute() {
      muted = !muted;
      applied(!muted);
    },
    setAway(to) {
      if (away === to) return;
      away = to;
      if (away) {
        audio.pause();
        void mixer?.context.suspend();
      } else {
        void mixer?.context.resume();
        goOn();
      }
    },
    destroy() {
      audio.pause();
      audio.removeAttribute('src');
      audio.load();
      mixer?.pad.stop();
      void mixer?.context.close();
    },
  };
}
