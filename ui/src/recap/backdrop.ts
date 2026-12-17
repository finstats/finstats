// The story's backdrop: one full-window WebGL shader behind every slide. Four moods, drawn in one set of three colours at a
// time, both blended from slide to slide so the backdrop never cuts. Drawn at a fraction of the window's size: it is all
// soft light, and it keeps a phone cool.

import { type Colour, coverCanvas, drawOn, letGo, makeProgram, readPalette, uniformsOf } from './draw';
import type { Pace } from './pace';

const MODES = {
  /** Arcs that radiate from above and below the middle, the opening's pulse. */
  rings: 0,
  /** Iridescent bands that flow across the top and bottom and leave the middle dark for the words. */
  waves: 1,
  /** Soft lights that drift, for lists. */
  blobs: 2,
  /** Streaks that fly out of the middle, for travelling (the time machine). */
  warp: 3,
};
export type Mode = keyof typeof MODES;

const THEMES = ['green', 'coral', 'teal', 'violet', 'gold'] as const;
export type Theme = (typeof THEMES)[number];

const VERT = `
attribute vec2 p;
void main() { gl_Position = vec4(p, 0.0, 1.0); }`;

const FRAG = `
#ifdef GL_FRAGMENT_PRECISION_HIGH
precision highp float;
#else
precision mediump float;
#endif
uniform vec2 res;
uniform float t;
uniform vec3 stage;
uniform vec3 a0; uniform vec3 a1; uniform vec3 a2;
uniform vec3 b0; uniform vec3 b1; uniform vec3 b2;
uniform float ma; uniform float mb; uniform float k;
uniform float energy;

// smoothstep wants its first edge below its second (the other way round is undefined, and some GPUs draw nothing):
// fade(lo, hi, x) is 1 below lo and 0 above hi.
float fade(float lo, float hi, float x) { return 1.0 - smoothstep(lo, hi, x); }

// Every corner of the noise's grid is worked out by the (up to) four squares that meet there, and must come out the same in
// each, or the squares show. So it is counted in whole numbers below 2^24, which a float holds exactly: the usual
// fract(sin(x) * 43758.5) blows the last bit up to the whole range, and some graphics cards differ in that bit.
float perm(float x) { return mod((34.0 * x + 57.0) * x, 256.0); }
float hash(vec2 q) { q = mod(floor(q + 0.5), 256.0); return perm(perm(q.x) + q.y) / 256.0; }
// Grain, a pixel of its own each: nothing has to agree.
float grain(vec2 q) { return fract(sin(dot(q, vec2(127.1, 311.7))) * 43758.5453); }
float noise(vec2 q) {
  vec2 i = floor(q), f = fract(q);
  f = f * f * (3.0 - 2.0 * f);
  return mix(mix(hash(i), hash(i + vec2(1.0, 0.0)), f.x), mix(hash(i + vec2(0.0, 1.0)), hash(i + vec2(1.0, 1.0)), f.x), f.y);
}
float fbm(vec2 q) { float v = 0.0, a = 0.5; for (int i = 0; i < 4; i++) { v += a * noise(q); q *= 2.03; a *= 0.5; } return v; }

vec3 pal(vec3 c0, vec3 c1, vec3 c2, float x) {
  x = fract(x);
  if (x < 0.3333) return mix(c0, c1, x * 3.0);
  if (x < 0.6666) return mix(c1, c2, (x - 0.3333) * 3.0);
  return mix(c2, c0, (x - 0.6666) * 3.0);
}

// Arcs radiating from two points beyond the top and bottom edges.
vec3 rings(vec2 uv, vec3 c0, vec3 c1, vec3 c2) {
  vec3 col = vec3(0.0);
  for (int s = 0; s < 2; s++) {
    float side = s == 0 ? 1.0 : -1.0;
    vec2 q = (uv - vec2(0.0, side * 1.25)) * vec2(0.62, 1.0);
    float d = length(q);
    float w = 0.0;
    vec3 band = vec3(0.0);
    for (int ch = 0; ch < 3; ch++) {
      float off = (float(ch) - 1.0) * 0.018;
      float b = sin((d + off) * 15.0 - t * (1.4 + energy));
      band[ch] = smoothstep(0.15, 0.95, b);
    }
    float reach = fade(0.55, 1.55, d) * smoothstep(0.32, 0.6, d);
    vec3 tint = pal(c0, c1, c2, d * 0.55 - t * 0.04 + side * 0.2);
    col += tint * band * reach;
  }
  return col;
}

// Bands that flow along a warped field, strongest at the top and bottom.
vec3 waves(vec2 uv, vec3 c0, vec3 c1, vec3 c2) {
  float warp = fbm(uv * 1.1 + vec2(t * 0.05, -t * 0.03));
  float f = uv.y * 1.35 + uv.x * 0.55 + warp * 1.9;
  vec3 band = vec3(0.0);
  for (int ch = 0; ch < 3; ch++) {
    float off = (float(ch) - 1.0) * 0.045;
    band[ch] = smoothstep(0.35, 1.0, sin((f + off) * 5.5 + t * 0.55));
  }
  float edge = smoothstep(0.18, 0.95, abs(uv.y + 0.12 * sin(uv.x * 1.7 + t * 0.2)));
  return pal(c0, c1, c2, f * 0.22 + t * 0.015) * band * edge;
}

// Soft lights drifting on slow orbits.
vec3 blobs(vec2 uv, vec3 c0, vec3 c1, vec3 c2) {
  vec3 col = vec3(0.0);
  for (int i = 0; i < 5; i++) {
    float fi = float(i);
    vec2 c = vec2(sin(t * 0.13 + fi * 1.9) * 0.75, cos(t * 0.11 + fi * 2.7) * 1.05);
    float g = exp(-dot(uv - c, uv - c) * (2.2 + fi * 0.4));
    vec3 tint = i == 0 ? c0 : (i == 1 ? c1 : (i == 2 ? c2 : (i == 3 ? c1 : c0)));
    col += tint * g * 0.9;
  }
  float hollow = smoothstep(0.0, 0.85, length(uv * vec2(1.2, 0.8)));
  return col * (0.35 + 0.65 * hollow);
}

// Streaks flying out of the middle.
vec3 warp(vec2 uv, vec3 c0, vec3 c1, vec3 c2) {
  float a = atan(uv.y, uv.x);
  float r = length(uv);
  float bins = 64.0;
  float id = floor((a + 3.14159) / 6.28318 * bins);
  float h = hash(vec2(id, 7.0));
  float centre = (id + 0.5) / bins * 6.28318 - 3.14159;
  float across = abs(a - centre) * r * bins / 6.28318 * 6.28318;
  float speed = 0.35 + h * 0.5 + energy * 0.6;
  float along = fract(r * 0.55 - t * speed + h * 9.0);
  float len = 0.08 + h * 0.18;
  float s = fade(0.0, len, along) * smoothstep(0.0, 0.02, along);
  float thin = fade(0.0, 0.16 + r * 0.08, across);
  float show = step(0.3, hash(vec2(id, floor(t * speed * 0.5 + h * 9.0))));
  vec3 tint = pal(c0, c1, c2, h + r * 0.2);
  vec3 glow = c0 * fade(0.1, 1.7, r) * 0.34;
  return tint * s * thin * show * smoothstep(0.06, 0.45, r) * 2.8 + glow;
}

vec3 scene(float m, vec2 uv, vec3 c0, vec3 c1, vec3 c2) {
  if (m < 0.5) return rings(uv, c0, c1, c2);
  if (m < 1.5) return waves(uv, c0, c1, c2);
  if (m < 2.5) return blobs(uv, c0, c1, c2);
  return warp(uv, c0, c1, c2);
}

void main() {
  vec2 uv = (gl_FragCoord.xy * 2.0 - res) / res.y;
  vec3 col = scene(ma, uv, a0, a1, a2);
  if (k > 0.001) col = mix(col, scene(mb, uv, b0, b1, b2), k);
  col = stage + col * (0.82 + energy * 0.3);
  col += (grain(gl_FragCoord.xy + fract(t) * 91.0) - 0.5) * 0.05;
  col *= fade(0.6, 2.3, length(uv * vec2(0.8, 1.0)));
  gl_FragColor = vec4(col, 1.0);
}`;

/** What is drawn: a mood in three colours. */
interface Scene { mode: number; colours: Colour[] }

export interface Backdrop {
  /** Turns to a mood and a set of colours over `ms`. */
  set(mode: Mode, theme: Theme, options?: { ms?: number; energy?: number }): void;
  /** A moment of more light and speed. */
  pulse(energy: number): void;
  pause(): void;
  resume(): void;
  destroy(): void;
}

/** Null where it cannot be drawn: app.css has a still one for that. */
export function createBackdrop(canvas: HTMLCanvasElement, { still, pace }: { still: boolean; pace: Pace }): Backdrop | null {
  const gl = drawOn(canvas, { antialias: false, alpha: false, premultipliedAlpha: false, powerPreference: 'low-power' });
  if (!gl) return null;
  let program: WebGLProgram;
  try {
    program = makeProgram(gl, VERT, FRAG);
  } catch (e) {
    console.warn('story backdrop:', e);
    return null;
  }
  gl.useProgram(program);
  coverCanvas(gl, program);
  const at = uniformsOf(gl, program);
  const { stage, themes } = readPalette(canvas.parentElement!, ({ colour }) => {
    const three = THEMES.map((theme) => [theme, [1, 2, 3].map((i) => colour(`${theme}-${i}`))]);
    return { stage: colour('stage'), themes: Object.fromEntries(three) as Record<Theme, Colour[]> };
  });

  let scene: Scene = { mode: MODES.rings, colours: themes.green };
  /** The scene it is turning into, how far it has come, and since when. */
  let turn: { to: Scene; share: number; from: number; ms: number } | null = { to: scene, share: 0, from: 0, ms: 1 };
  let energy = 0.2, energyTo = 0.2;
  let frame = 0, last = performance.now(), clock = 0, running = true, skipped = 0;

  const resize = () => {
    const width = Math.max(1, Math.round(canvas.clientWidth * pace.now.scale));
    const height = Math.max(1, Math.round(canvas.clientHeight * pace.now.scale));
    if (canvas.width === width && canvas.height === height) return;
    canvas.width = width;
    canvas.height = height;
    gl.viewport(0, 0, width, height);
  };
  const sized = new ResizeObserver(resize);
  sized.observe(canvas);

  /** How far the turn has come, eased; at its end the scene it turned into is the scene. */
  function turnOn(now: number) {
    if (!turn) return;
    // A frame's time is when it began, which can be before the turn did: below nothing the curve runs away upwards.
    const k = Math.max(0, Math.min(1, (now - turn.from) / turn.ms));
    turn.share = k * k * (3 - 2 * k);
    if (k < 1) return;
    scene = turn.to;
    turn = null;
  }

  const draw = () => {
    const next = turn?.to ?? scene;
    resize();
    gl.uniform2f(at('res'), canvas.width, canvas.height);
    gl.uniform1f(at('t'), clock);
    gl.uniform3fv(at('stage'), stage);
    scene.colours.forEach((colour, i) => gl.uniform3fv(at(`a${i}`), colour));
    next.colours.forEach((colour, i) => gl.uniform3fv(at(`b${i}`), colour));
    gl.uniform1f(at('ma'), scene.mode);
    gl.uniform1f(at('mb'), next.mode);
    gl.uniform1f(at('k'), turn?.share ?? 0);
    gl.uniform1f(at('energy'), energy);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
  };

  function step(now: number) {
    if (!running) return;
    frame = requestAnimationFrame(step);
    const seconds = Math.min(0.1, (now - last) / 1000);
    last = now;
    pace.frame(now);
    clock += seconds * (still ? 0.15 : 1);
    turnOn(now);
    energy += (energyTo - energy) * Math.min(1, seconds * 2);
    skipped = (skipped + 1) % pace.now.every;
    if (!skipped) draw();
  }
  frame = requestAnimationFrame(step);

  return {
    set(mode, theme, { ms = 1400, energy: to = 0.25 } = {}) {
      if (turn) scene = turn.to;   // a turn under way finishes where it was going
      turn = { to: { mode: MODES[mode], colours: themes[theme] }, share: 0, from: performance.now(), ms: still ? 1 : ms };
      energyTo = to;
    },
    pulse(to) { energy = Math.max(energy, to); },
    pause() {
      running = false;
      cancelAnimationFrame(frame);
    },
    resume() {
      if (running) return;
      running = true;
      last = performance.now();
      frame = requestAnimationFrame(step);
    },
    destroy() {
      running = false;
      cancelAnimationFrame(frame);
      sized.disconnect();
      letGo(gl);
    },
  };
}
