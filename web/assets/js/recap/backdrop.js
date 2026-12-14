// The story's backdrop: one full-window WebGL shader behind every slide. Four moods, drawn in one set of three
// colours at a time, both blended from slide to slide so the backdrop never cuts:
//   rings  arcs that radiate from above and below the middle, the opening's pulse
//   waves  iridescent bands that flow across the top and bottom and leave the middle dark for the words
//   blobs  soft lights that drift, for lists
//   warp   streaks that fly out of the middle, for travelling (the time machine)
// The colours are the --story-* tokens (brand.css), read through the browser so a token stays the only place a colour
// is written. Drawn at a fraction of the window's size: it is all soft light, and it keeps a phone cool.

export const MODES = { rings: 0, waves: 1, blobs: 2, warp: 3 };
export const THEMES = ['green', 'coral', 'teal', 'violet', 'gold'];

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

/** A token's colour as three 0..1 numbers, resolved by the browser (a token may be `light-dark()`). */
function tokenColour(probe, name) {
  probe.style.color = `var(${name})`;
  const parts = (getComputedStyle(probe).color.match(/[\d.]+/g) || ['0', '0', '0']).slice(0, 3).map(Number);
  return parts.map((x) => x / 255);
}

export function createBackdrop(canvas, { reducedMotion = false, pace = null } = {}) {
  const gl = canvas.getContext('webgl', { antialias: false, alpha: false, premultipliedAlpha: false, powerPreference: 'low-power' });
  if (!gl) return null;
  const shader = (type, src) => {
    const s = gl.createShader(type);
    gl.shaderSource(s, src);
    gl.compileShader(s);
    if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(s) || 'shader');
    return s;
  };
  let prog;
  try {
    prog = gl.createProgram();
    gl.attachShader(prog, shader(gl.VERTEX_SHADER, VERT));
    gl.attachShader(prog, shader(gl.FRAGMENT_SHADER, FRAG));
    gl.linkProgram(prog);
    if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(prog) || 'link');
  } catch (e) {
    console.warn('story backdrop:', e);
    return null;
  }
  gl.useProgram(prog);
  const buf = gl.createBuffer();
  gl.bindBuffer(gl.ARRAY_BUFFER, buf);
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
  const loc = gl.getAttribLocation(prog, 'p');
  gl.enableVertexAttribArray(loc);
  gl.vertexAttribPointer(loc, 2, gl.FLOAT, false, 0, 0);
  const u = {};
  for (const n of ['res', 't', 'stage', 'a0', 'a1', 'a2', 'b0', 'b1', 'b2', 'ma', 'mb', 'k', 'energy']) u[n] = gl.getUniformLocation(prog, n);

  const probe = document.createElement('span');
  probe.style.display = 'none';
  canvas.after(probe);
  const palettes = Object.fromEntries(THEMES.map((th) => [th, [1, 2, 3].map((i) => tokenColour(probe, `--story-${th}-${i}`))]));
  const stage = tokenColour(probe, '--story-stage');
  probe.remove();

  // The scene now (a), the scene it is turning into (b), and how far (k, eased in the frame loop).
  const st = { a: palettes.green, ma: MODES.rings, b: palettes.green, mb: MODES.rings, k: 0, from: 0, dur: 1, energy: 0.2, energyTo: 0.2 };
  let raf = 0, t0 = performance.now(), last = t0, clock = 0, running = true;
  let odd = 0;

  function resize() {
    const scale = pace ? pace.now.scale : 0.5;
    const w = Math.max(1, Math.round(canvas.clientWidth * scale)), hgt = Math.max(1, Math.round(canvas.clientHeight * scale));
    if (canvas.width !== w || canvas.height !== hgt) { canvas.width = w; canvas.height = hgt; gl.viewport(0, 0, w, hgt); }
  }
  const ro = typeof ResizeObserver === 'function' ? new ResizeObserver(resize) : null;
  if (ro) ro.observe(canvas);

  function frame(now) {
    raf = 0;
    if (!running) return;
    const dt = Math.min(0.1, (now - last) / 1000);
    last = now;
    if (pace) pace.frame(now);
    clock += dt * (reducedMotion ? 0.15 : 1);
    if (st.k < 1 && st.mb !== null) {
      // A frame's time is when it began, which can be before the turn did: below nothing the curve runs away upwards.
      const raw = Math.max(0, Math.min(1, (now - st.from) / st.dur));
      st.k = raw * raw * (3 - 2 * raw);
      if (raw >= 1) { st.a = st.b; st.ma = st.mb; st.k = 0; st.mb = null; }
    }
    st.energy += (st.energyTo - st.energy) * Math.min(1, dt * 2);
    if (pace && pace.now.every > 1 && (odd = (odd + 1) % pace.now.every)) { raf = requestAnimationFrame(frame); return; }
    resize();
    gl.uniform2f(u.res, canvas.width, canvas.height);
    gl.uniform1f(u.t, clock);
    gl.uniform3fv(u.stage, stage);
    gl.uniform3fv(u.a0, st.a[0]); gl.uniform3fv(u.a1, st.a[1]); gl.uniform3fv(u.a2, st.a[2]);
    const b = st.mb === null ? st.a : st.b;
    gl.uniform3fv(u.b0, b[0]); gl.uniform3fv(u.b1, b[1]); gl.uniform3fv(u.b2, b[2]);
    gl.uniform1f(u.ma, st.ma);
    gl.uniform1f(u.mb, st.mb === null ? st.ma : st.mb);
    gl.uniform1f(u.k, st.mb === null ? 0 : st.k);
    gl.uniform1f(u.energy, st.energy);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
    raf = requestAnimationFrame(frame);
  }
  raf = requestAnimationFrame(frame);

  return {
    /** Turn to a mood and a set of colours over `ms`. */
    set(mode, theme, { ms = 1400, energy = 0.25 } = {}) {
      const m = MODES[mode] ?? MODES.waves, p = palettes[theme] || palettes.green;
      if (st.mb !== null) { st.a = st.b; st.ma = st.mb; }   // a turn under way finishes where it was going
      st.b = p; st.mb = m; st.k = 0; st.from = performance.now(); st.dur = reducedMotion ? 1 : ms;
      st.energyTo = energy;
    },
    pulse(amount = 0.8) { st.energy = Math.max(st.energy, amount); },
    pause() { running = false; if (raf) cancelAnimationFrame(raf); raf = 0; },
    resume() { if (!running) { running = true; last = performance.now(); raf = requestAnimationFrame(frame); } },
    destroy() {
      running = false;
      if (raf) cancelAnimationFrame(raf);
      if (ro) ro.disconnect();
      const lose = gl.getExtension('WEBGL_lose_context');
      if (lose) lose.loseContext();
    },
    palette: (theme) => palettes[theme] || palettes.green,
    elapsed: () => (performance.now() - t0) / 1000,
  };
}
