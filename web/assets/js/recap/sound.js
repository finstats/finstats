// The story's sound. Most slides play a title of the year's own theme song (a show's opening, a film's theme: what
// Jellyfin keeps beside it, its "theme songs"); the ones between them (the opening, a question before an answer, the
// end) and every title without one play a quiet pad made here, the way a film has a score under its scenes.
//
// A theme song comes through FinStats (`GET /api/theme/item/{id}`), same origin, so the page's own policy plays it and
// Jellyfin's key never reaches the browser. It plays in an <audio> element routed into the same Web Audio graph as the
// pad, so one gain sets how loud both are and a change of song fades rather than cuts. Theme songs are short: one loops while its
// slide wants it. Nothing is asked for until the story starts.

const MUTE_KEY = 'finstats.recap.muted';
const VOLUME_KEY = 'finstats.recap.volume';
const validId = (id) => typeof id === 'string' && /^[0-9a-f]{32}$/.test(id);
/** Where a title's theme song is asked for. */
export const themeUrl = (id) => `/api/theme/item/${encodeURIComponent(id)}`;
/** How loud a theme song plays under the story, beside the pad's own level. */
const SONG_LEVEL = 0.8;

// ---------------------------------------------------------------- the pad
// Four chords, a slow filter, a soft pulse: a few oscillators and nothing recorded.
const CHORDS = [[57, 60, 64, 69], [53, 57, 60, 65], [48, 52, 55, 60], [55, 59, 62, 67]];
const midi = (n) => 440 * Math.pow(2, (n - 69) / 12);

function makePad(ctx, out) {
  const bus = ctx.createGain();
  bus.gain.value = 0;
  const filter = ctx.createBiquadFilter();
  filter.type = 'lowpass';
  filter.frequency.value = 900;
  filter.Q.value = 0.7;
  const lfo = ctx.createOscillator(), lfoAmt = ctx.createGain();
  lfo.frequency.value = 0.07;
  lfoAmt.gain.value = 500;
  lfo.connect(lfoAmt).connect(filter.frequency);
  lfo.start();
  filter.connect(bus).connect(out);
  const voices = [0, 1, 2, 3].map(() => {
    const g = ctx.createGain();
    g.gain.value = 0.09;
    const oscs = [-6, 6].map((cents) => {
      const o = ctx.createOscillator();
      o.type = 'sawtooth';
      o.detune.value = cents;
      o.connect(g);
      o.start();
      return o;
    });
    g.connect(filter);
    return oscs;
  });
  const sub = ctx.createOscillator(), subG = ctx.createGain();
  sub.type = 'sine';
  subG.gain.value = 0.16;
  sub.connect(subG).connect(bus);
  sub.start();
  // A heartbeat on the sub, at 84 a minute: the pad breathes with the slide.
  const beat = ctx.createGain();
  beat.gain.value = 0;
  const kick = ctx.createOscillator();
  kick.type = 'sine';
  kick.frequency.value = 52;
  kick.connect(beat).connect(bus);
  kick.start();
  let chord = 0, timer = 0, beatTimer = 0;
  const setChord = (i, at) => {
    CHORDS[i].forEach((n, v) => voices[v].forEach((o) => o.frequency.setTargetAtTime(midi(n), at, 0.6)));
    sub.frequency.setTargetAtTime(midi(CHORDS[i][0] - 12), at, 0.6);
  };
  setChord(0, ctx.currentTime);
  const tickBeat = () => {
    const now = ctx.currentTime;
    beat.gain.cancelScheduledValues(now);
    beat.gain.setValueAtTime(0.0001, now);
    beat.gain.exponentialRampToValueAtTime(0.22, now + 0.015);
    beat.gain.exponentialRampToValueAtTime(0.0001, now + 0.32);
  };
  return {
    on(level = 0.55) {
      const now = ctx.currentTime;
      bus.gain.cancelScheduledValues(now);
      bus.gain.setTargetAtTime(level, now, 0.5);
      if (!timer) timer = setInterval(() => { chord = (chord + 1) % CHORDS.length; setChord(chord, ctx.currentTime); }, 5700);
      if (!beatTimer) beatTimer = setInterval(tickBeat, 60000 / 84);
    },
    off() {
      bus.gain.cancelScheduledValues(ctx.currentTime);
      bus.gain.setTargetAtTime(0, ctx.currentTime, 0.35);
      clearInterval(timer); timer = 0;
      clearInterval(beatTimer); beatTimer = 0;
    },
    stop() { this.off(); [lfo, sub, kick, ...voices.flat()].forEach((o) => { try { o.stop(); } catch { /* stopped */ } }); },
  };
}

// The click's six variants: [pitch, speed], 1 being the plain one. Higher ones are quicker, as a smaller thing ticks.
const TICKS = [[0.82, 0.8], [0.9, 0.9], [1, 1], [1.08, 1.12], [1.18, 1.25], [1.3, 1.4]];

// ---------------------------------------------------------------- the player
/**
 * The story's sound, made once when the story starts (from the click that starts it, so the browser lets it play).
 * `onChange({ track, playing, muted, volume })` hears every change, for the chip and the volume.
 */
export function createSound(onChange = () => {}) {
  let muted = false;
  let volume = 1;   // 0 to 1, as the slider says it; never 0, which is muted instead, so unmuting has a level to go back to
  try {
    muted = localStorage.getItem(MUTE_KEY) === '1';
    const kept = Number(localStorage.getItem(VOLUME_KEY));
    if (kept > 0 && kept <= 1) volume = kept;
  } catch { /* private mode */ }
  const keep = () => { try { localStorage.setItem(MUTE_KEY, muted ? '1' : '0'); localStorage.setItem(VOLUME_KEY, String(volume)); } catch { /* private mode */ } };
  // An ear hears loudness by ratio: squared, the middle of the slider sounds like about half.
  const level = () => (muted ? 0 : volume * volume);
  const AC = window.AudioContext || window.webkitAudioContext;
  const ctx = AC ? new AC() : null;
  const master = ctx ? ctx.createGain() : null;
  if (ctx) { master.gain.value = level(); master.connect(ctx.destination); }
  const pad = ctx ? makePad(ctx, master) : null;

  // The theme song: one element for the whole story, its own gain for the fades.
  const audio = new Audio();
  audio.loop = true;
  audio.preload = 'auto';
  const songGain = ctx ? ctx.createGain() : null;
  if (ctx) {
    songGain.gain.value = 0;
    ctx.createMediaElementSource(audio).connect(songGain).connect(master);
  } else audio.volume = SONG_LEVEL * level();

  let want = null;          // the title the story wants now: {id, name, sub} or null for the pad
  let playing = false;
  let away = false;         // the tab is hidden: nothing sounds, and everything goes on where it was when it is seen again
  let lastTick = -1;        // the click variant played last, never played twice in a row
  const silent = new Set(); // titles found to have no theme song: the pad plays for them at once

  const tell = () => onChange({ track: playing ? want : null, playing: playing && !muted, muted, volume });
  const fadeSong = (to, s = 0.4) => { if (songGain) { songGain.gain.cancelScheduledValues(ctx.currentTime); songGain.gain.setTargetAtTime(to, ctx.currentTime, s / 3); } };
  const padOn = () => { if (pad && !muted) pad.on(); };

  audio.addEventListener('playing', () => {
    // A song that was still on its way when its slide was left: the pad has the stage, and keeps it.
    if (away || !want || silent.has(want.id)) { audio.pause(); return; }
    playing = true;
    if (pad) pad.off();
    fadeSong(SONG_LEVEL);
    tell();
  });
  audio.addEventListener('pause', () => { playing = false; tell(); });
  audio.addEventListener('error', () => {
    // No theme song (404), or one the browser cannot play: the pad, and never asked for again.
    if (want) silent.add(want.id);
    playing = false;
    padOn();
    tell();
  });

  function stopSong() {
    fadeSong(0, 0.3);
    const was = audio.src;
    setTimeout(() => { if (audio.src === was && (!want || silent.has(want.id))) audio.pause(); }, 350);
    playing = false;
  }

  function playSong(t) {
    if (!t || silent.has(t.id)) { stopSong(); padOn(); return; }
    fadeSong(0, 0.25);
    audio.src = themeUrl(t.id);
    goOn();
  }

  /** Let the song sound, unless something keeps it quiet. */
  function goOn() {
    if (muted || away || !want || silent.has(want.id)) return;
    const p = audio.play();
    if (p && typeof p.catch === 'function') p.catch(() => {});
  }

  /** After a change of `muted` or `volume`: kept, heard and told. A song paused by muting goes on where it was. */
  function applied(wasMuted) {
    keep();
    if (master) master.gain.setTargetAtTime(level(), ctx.currentTime, wasMuted === muted ? 0.03 : 0.1);
    else audio.volume = SONG_LEVEL * level();
    if (muted && !wasMuted) { audio.pause(); if (pad) pad.off(); }
    else if (!muted && wasMuted) {
      if (want && !silent.has(want.id)) goOn();
      else padOn();
    }
    tell();
  }

  return {
    /** Play a title's theme song (`{id, name, sub}`), the pad (`null`), or keep what plays (`'keep'`). */
    set(track) {
      if (track === 'keep') return;
      const t = track && validId(track.id) ? track : null;
      if (t && want && want.id === t.id) return;
      want = t;
      if (t && !silent.has(t.id)) playSong(t);
      else { stopSong(); padOn(); }
      tell();
    },
    /** A short soft click, like a dial's detent: the countdown's glance landing on a poster. `level` 1 is a light tick,
     *  higher is a firmer, lower one (a poster picked). The same click each time, at one of six pitches and speeds
     *  (never the one just played) with a little jitter on top, so a run of them never sounds like one sound repeated.
     *  Made here, a blip of a few milliseconds; nothing is loaded. */
    tick(level = 1) {
      if (!ctx || muted || ctx.state !== 'running') return;
      let v;
      do { v = Math.floor(Math.random() * TICKS.length); } while (TICKS.length > 1 && v === lastTick);
      lastTick = v;
      const [pitchBy, speed] = TICKS[v];
      const jitter = 1 + (Math.random() - 0.5) * 0.06;
      const now = ctx.currentTime;
      const o = ctx.createOscillator(), g = ctx.createGain(), f = ctx.createBiquadFilter();
      o.type = 'triangle';
      const pitch = (2400 / Math.sqrt(level)) * pitchBy * jitter;
      const fall = (0.03 / speed) * (1 + level * 0.15), decay = (0.035 + 0.02 * level) / speed;
      o.frequency.setValueAtTime(pitch, now);
      o.frequency.exponentialRampToValueAtTime(pitch * 0.45, now + fall);
      f.type = 'bandpass';
      f.frequency.value = pitch * 0.8;
      f.Q.value = 0.7;
      // Loud enough to sit beside a theme song; still a click, over in a few hundredths.
      g.gain.setValueAtTime(0.0001, now);
      g.gain.exponentialRampToValueAtTime(Math.min(0.7, 0.24 * level * (0.85 + Math.random() * 0.3)), now + 0.002);
      g.gain.exponentialRampToValueAtTime(0.0001, now + decay);
      o.connect(f).connect(g).connect(master);
      o.start(now);
      o.stop(now + decay + 0.05);
    },
    get muted() { return muted; },
    get volume() { return volume; },
    /** How loud, 0 to 1. Nothing is muted, and anything above it is not. */
    setVolume(v) {
      const was = muted;
      muted = !(v > 0);
      if (!muted) volume = Math.min(1, v);
      applied(was);
    },
    toggleMute() {
      muted = !muted;
      applied(!muted);
      return muted;
    },
    /** The tab hidden (`true`) or seen again: a story nobody sees is not heard either. */
    setAway(on) {
      if (away === on) return;
      away = on;
      if (on) { audio.pause(); if (ctx) ctx.suspend(); } else { if (ctx) ctx.resume(); goOn(); }
    },
    /** Called from the click that starts the story: the browser lets sound start only from a person's action. */
    unlock() { if (ctx && ctx.state === 'suspended') ctx.resume(); },
    destroy() {
      audio.pause();
      audio.removeAttribute('src');
      audio.load();
      if (pad) pad.stop();
      if (ctx) ctx.close();
    },
  };
}
