// The top-five card pack, as a real 3D object: a glossy heat-sealed pouch, drawn as meshes in WebGL. The body swells
// like a pillow between crimped seals and side seams, with a few creases; a hang hole and a tear notch are cut through
// it; studio light slides over its gloss as it turns. Its top strip is a mesh of its own: as the seal is cut, a hot spot
// running along it, the strip curls up behind the cut, and at the end it is torn off and thrown away while light rises
// from the open top, and the pouch drops away (the cards are the page's own, story.js). Slide a finger along the top
// to cut it (let go early and it seals again); a tap unzips it by itself.
// `print`: the words on its front ({ band, title, foot }), in the page's language.
// Colours are the --story-* tokens, read through the browser; the print is drawn into a texture.

const W = 0.6, H = 0.92;                 // half width, half height
const SEAL_TOP = 0.15, SEAL_BOTTOM = 0.09, SEAM = 0.05;
const CUT = H - SEAL_TOP - 0.03;         // the tear line, just under the top seal
const T = 0.1;                           // how far the body swells, each side

const VERT = `
attribute vec3 aPos;          // x, y on the pouch; z: +1 front, -1 back
uniform mat4 uProj, uMV;
uniform float uStrip, uTear, uGone, uTime;
varying vec3 vN, vP;
varying vec2 vUv, vObj;
varying float vSide;
const float W = ${W}, H = ${H}, ST = ${SEAL_TOP}, SB = ${SEAL_BOTTOM}, SM = ${SEAM}, CUT = ${CUT}, T = ${T};

// Whole numbers, so that squares side by side agree on the corner they share (see backdrop.js).
float perm(float x) { return mod((34.0 * x + 57.0) * x, 256.0); }
float hash(vec2 q) { q = mod(floor(q + 0.5), 256.0); return perm(perm(q.x) + q.y) / 256.0; }
float noise(vec2 q) { vec2 i = floor(q), f = fract(q); f = f * f * (3.0 - 2.0 * f);
  return mix(mix(hash(i), hash(i + vec2(1, 0)), f.x), mix(hash(i + vec2(0, 1)), hash(i + vec2(1, 1)), f.x), f.y); }

// How far the surface stands off the middle plane at (x, y): a pillow between the seals, crimped ridges on the seals.
float swell(vec2 p) {
  float top = H - ST, bottom = -H + SB, side = W - SM;
  float bx = 1.0 - smoothstep(side - 0.22, side, abs(p.x));
  float by = (1.0 - smoothstep(top - 0.3, top, p.y)) * (1.0 - smoothstep(-bottom - 0.22, -bottom, -p.y));
  float body = T * sqrt(max(bx * by, 0.0));
  float crease = (noise(p * 5.0) - 0.5) * 0.012 * by * bx + (noise(p * 13.0 + 3.0) - 0.5) * 0.004;
  float inSeal = step(top, p.y) + step(p.y, bottom) + step(side, abs(p.x));
  float crimp = 0.0025 * sin(p.x * 170.0) * step(top, p.y) + 0.0025 * sin(p.x * 170.0) * step(p.y, bottom);
  return mix(body + crease, 0.003 + crimp, clamp(inSeal, 0.0, 1.0));
}

// The strip above the tear line. Behind the cut it comes away: the torn end bends up off the pack along an arc that
// starts at the cut point, so the gap at the tear opens wider the further the cut has run, and the free end lifts a
// little towards the viewer. Ahead of the cut it is still sealed and stays put. At the end it is thrown off whole.
vec3 peel(vec3 q) {
  if (uStrip < 0.5) return q;
  float cx = -W + uTear * 2.0 * W;
  float s = max(0.0, cx - q.x);                 // how far behind the cut, along the strip
  float h = q.y - CUT;                          // how far up the strip, from the tear line
  if (s > 0.0) {
    float k = 1.6 * smoothstep(0.0, 0.25, uTear) + 0.4;   // how tightly it curls
    float a = k * s;
    vec2 arc = vec2(cx - sin(a) / k, CUT + (1.0 - cos(a)) / k);
    vec2 up = vec2(sin(a), cos(a));
    q.xy = arc + up * h;
    q.z += s * 0.18;
  }
  if (uGone > 0.0) {
    float g = uGone;
    float r = g * 2.6;
    vec3 c = q - vec3(W, CUT, 0.0);
    float cr = cos(r), sr = sin(r);
    c = vec3(cr * c.x - sr * c.y, sr * c.x + cr * c.y, c.z);
    q = c + vec3(W, CUT, 0.0) + vec3(g * 0.9, g * 1.9 - g * g * 0.4, g * 0.9);
  }
  return q;
}

vec3 place(vec2 p, float side) { return peel(vec3(p, side * swell(p))); }

void main() {
  vec2 p = aPos.xy;
  float side = aPos.z;
  vec3 q = place(p, side);
  float e = 0.004;
  vec3 dx = place(p + vec2(e, 0.0), side) - place(p - vec2(e, 0.0), side);
  vec3 dy = place(p + vec2(0.0, e), side) - place(p - vec2(0.0, e), side);
  vec3 n = normalize(cross(dx, dy)) * side;
  vec4 v = uMV * vec4(q, 1.0);
  vP = v.xyz;
  vN = normalize(mat3(uMV[0].xyz, uMV[1].xyz, uMV[2].xyz) * n);
  vUv = vec2(p.x / (2.0 * W) + 0.5, (H - p.y) / (2.0 * H));
  vObj = p;
  vSide = side;
  gl_Position = uProj * v;
}`;

const FRAG = `
#ifdef GL_FRAGMENT_PRECISION_HIGH
precision highp float;
#else
precision mediump float;
#endif
uniform sampler2D uPrint;
uniform float uHasPrint, uTear, uSpot, uGone, uStrip;
uniform vec3 uBack, uHot, uRimA, uRimB;
varying vec3 vN, vP;
varying vec2 vUv, vObj;
varying float vSide;
const float W = ${W}, CUT = ${CUT};

// A photo studio, as a reflection: a tall softbox to the left, a long one overhead, coloured light from the sides.
vec3 studio(vec3 r) {
  float left = exp(-pow((r.x + 0.5) / 0.16, 2.0)) * smoothstep(-0.4, 0.5, r.y);
  float top = exp(-pow((r.y - 0.86) / 0.1, 2.0)) * (1.0 - smoothstep(0.2, 0.9, abs(r.x)));
  float right = exp(-pow((r.x - 0.75) / 0.25, 2.0));
  return vec3(1.0) * (left * 1.1 + top * 0.3) + mix(uRimA, uRimB, 0.5 + 0.5 * r.y) * right * 0.7 + uRimA * 0.05;
}

void main() {
  vec4 print = uHasPrint > 0.5 ? texture2D(uPrint, vUv) : vec4(uBack, 1.0);
  if (print.a < 0.5) discard;                   // the hang hole and the notch go through
  vec3 base = vSide > 0.0 ? print.rgb : mix(uBack, print.rgb, 0.12);
  vec3 n = normalize(vN);
  if (!gl_FrontFacing) n = -n;
  vec3 v = normalize(-vP);
  vec3 l = normalize(vec3(-0.5, 0.8, 0.6));
  float diff = 0.45 + 0.55 * max(dot(n, l), 0.0);
  vec3 hv = normalize(l + v);
  float spec = pow(max(dot(n, hv), 0.0), 160.0) * 0.9 + pow(max(dot(n, hv), 0.0), 18.0) * 0.08;
  float fres = 0.05 + 0.95 * pow(1.0 - max(dot(n, v), 0.0), 4.0);
  vec3 r = reflect(-v, n);
  vec3 col = base * diff * 0.85 + studio(r) * (0.1 + fres * 0.75) + spec;
  // The cut: hot behind the spot and cooling, the spot itself burning white.
  float cx = -W + uTear * 2.0 * W;
  if (uTear > 0.0 && uGone < 1.0) {
    float onLine = 1.0 - smoothstep(0.0, 0.012, abs(vObj.y - CUT));
    float behind = step(vObj.x, cx);
    float cool = exp(-max(0.0, cx - vObj.x) * 3.0);
    col += mix(uHot, vec3(1.0), 0.3) * onLine * behind * (0.25 + 1.4 * cool * uSpot);
    float sd = length(vObj - vec2(cx, CUT));
    col += mix(uHot, vec3(1.0), 0.55) * uSpot * (exp(-sd * sd * 900.0) * 2.5 + exp(-sd * sd * 60.0) * 0.6);
  }
  float fade = uStrip > 0.5 ? 1.0 - smoothstep(0.55, 1.0, uGone) : 1.0;
  gl_FragColor = vec4(col * fade, fade);
}`;

// The glow in the air (the spot, the light out of the top): a soft round billboard, added on top.
const GLOW_VERT = `
attribute vec2 aCorner;
uniform mat4 uProj, uMV;
uniform vec3 uAt;
uniform float uSize;
varying vec2 vC;
void main() { vec4 v = uMV * vec4(uAt, 1.0); v.xy += aCorner * uSize; vC = aCorner; gl_Position = uProj * v; }`;
const GLOW_FRAG = `
precision mediump float;
uniform vec3 uCol;
uniform float uPower;
varying vec2 vC;
void main() { float d = length(vC); float g = (exp(-d * d * 18.0) * 0.9 + exp(-d * d * 3.5) * 0.35) * (1.0 - smoothstep(0.6, 1.0, d)) * uPower; gl_FragColor = vec4(uCol * g, g); }`;


// ---------------------------------------------------------------- small matrix kit (column-major)
const mul = (a, b) => {
  const o = new Float32Array(16);
  for (let c = 0; c < 4; c++) for (let r = 0; r < 4; r++) {
    let s = 0;
    for (let k = 0; k < 4; k++) s += a[k * 4 + r] * b[c * 4 + k];
    o[c * 4 + r] = s;
  }
  return o;
};
const perspective = (fovy, aspect, near, far) => {
  const f = 1 / Math.tan(fovy / 2), nf = 1 / (near - far);
  return new Float32Array([f / aspect, 0, 0, 0, 0, f, 0, 0, 0, 0, (far + near) * nf, -1, 0, 0, 2 * far * near * nf, 0]);
};
const translate = (x, y, z) => new Float32Array([1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, x, y, z, 1]);
const rotX = (a) => { const c = Math.cos(a), s = Math.sin(a); return new Float32Array([1, 0, 0, 0, 0, c, s, 0, 0, -s, c, 0, 0, 0, 0, 1]); };
const rotY = (a) => { const c = Math.cos(a), s = Math.sin(a); return new Float32Array([c, 0, -s, 0, 0, 1, 0, 0, s, 0, c, 0, 0, 0, 0, 1]); };
const rotZ = (a) => { const c = Math.cos(a), s = Math.sin(a); return new Float32Array([c, s, 0, 0, -s, c, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]); };

/** Both faces of a part of the pouch, as a grid from (x0, y0) to (x1, y1). */
function grid(x0, x1, y0, y1, nx, ny) {
  const pos = [], idx = [];
  for (const side of [1, -1]) {
    const base = pos.length / 3;
    for (let j = 0; j <= ny; j++) for (let i = 0; i <= nx; i++) pos.push(x0 + ((x1 - x0) * i) / nx, y0 + ((y1 - y0) * j) / ny, side);
    for (let j = 0; j < ny; j++) for (let i = 0; i < nx; i++) {
      const a = base + j * (nx + 1) + i, b = a + 1, c = a + nx + 1, d = c + 1;
      idx.push(a, b, d, a, d, c);
    }
  }
  return { pos: new Float32Array(pos), idx: new Uint16Array(idx) };
}

function tokenColour(probe, name) {
  probe.style.color = `var(${name})`;
  return (getComputedStyle(probe).color.match(/[\d.]+/g) || ['0', '0', '0']).slice(0, 3).map((x) => Number(x) / 255);
}
function tokenCss(probe, name) { probe.style.color = `var(${name})`; return getComputedStyle(probe).color; }

/** The print on the front: a dark glossy pouch, a band in the slide's light, a big 5, the words, the seals, the hole. */
async function printTexture(probe, print) {
  const PW = 1024, PH = Math.round(1024 * (H / W));
  const c = document.createElement('canvas');
  c.width = PW;
  c.height = PH;
  const g = c.getContext('2d');
  const px = (x) => ((x / W) * 0.5 + 0.5) * PW, py = (y) => ((H - y) / (2 * H)) * PH;
  const stage = tokenCss(probe, '--story-stage'), ink = tokenCss(probe, '--story-ink'), soft = tokenCss(probe, '--story-ink-faint');
  const acc = tokenCss(probe, '--story-violet-1'), acc2 = tokenCss(probe, '--story-teal-1'), acc3 = tokenCss(probe, '--story-violet-3'), green = tokenCss(probe, '--story-green-1');
  await Promise.all([document.fonts.load('900 300px "Outfit Variable"'), document.fonts.load('700 40px "Inter Variable"')]).catch(() => {});
  // The body: near black, a breath of the light at the top.
  const body = g.createLinearGradient(0, 0, PW * 0.3, PH);
  body.addColorStop(0, acc);
  body.addColorStop(0.18, stage);
  body.addColorStop(1, stage);
  g.fillStyle = body;
  g.fillRect(0, 0, PW, PH);
  // Streaks across the body, the slide's colours.
  g.save();
  g.globalAlpha = 0.5;
  for (let i = 0; i < 14; i++) {
    const x = PW * (0.55 + ((i * 37) % 40) / 100), y = PH * (0.35 + ((i * 53) % 55) / 100), len = 60 + ((i * 29) % 90);
    g.strokeStyle = i % 2 ? acc2 : acc3;
    g.lineWidth = 3 + (i % 3);
    g.beginPath();
    g.moveTo(x, y);
    g.lineTo(x + len * 0.45, y - len);
    g.stroke();
  }
  g.restore();
  // The seals: bare, ridged.
  for (const [y0, y1] of [[0, py(H - SEAL_TOP)], [py(-H + SEAL_BOTTOM), PH]]) {
    g.fillStyle = stage;
    g.fillRect(0, y0, PW, y1 - y0);
    g.globalAlpha = 0.18;
    g.fillStyle = ink;
    for (let x = 0; x < PW; x += 9) g.fillRect(x, y0, 3, y1 - y0);
    g.globalAlpha = 1;
  }
  // The tear line, a dashed rule just under the top seal.
  g.strokeStyle = soft;
  g.lineWidth = 3;
  g.setLineDash([16, 10]);
  g.beginPath();
  g.moveTo(px(-W + 0.08), py(CUT));
  g.lineTo(px(W - 0.08), py(CUT));
  g.stroke();
  g.setLineDash([]);
  // The band, under the seal.
  const bandTop = py(CUT - 0.08), bandH = PH * 0.055;
  const band = g.createLinearGradient(0, 0, PW, 0);
  band.addColorStop(0, acc2);
  band.addColorStop(0.5, acc3);
  band.addColorStop(1, acc2);
  g.fillStyle = band;
  g.fillRect(0, bandTop, PW, bandH);
  g.fillStyle = stage;
  g.font = '800 46px "Outfit Variable", sans-serif';
  g.textAlign = 'center';
  g.textBaseline = 'middle';
  g.fillText(print.band, PW / 2, bandTop + bandH / 2 + 2);
  // The big five.
  g.font = '900 520px "Outfit Variable", sans-serif';
  const five = g.createLinearGradient(0, PH * 0.4, 0, PH * 0.75);
  five.addColorStop(0, acc2);
  five.addColorStop(1, acc3);
  g.fillStyle = five;
  g.fillText('5', PW / 2, PH * 0.56);
  // The words: what it is, whose, when.
  g.fillStyle = ink;
  // A year's title fits at 64 px; "Last 12 months on screen" is set smaller until it does too.
  for (let size = 64; size >= 32; size -= 4) {
    g.font = `800 ${size}px "Outfit Variable", sans-serif`;
    if (g.measureText(print.title).width <= PW * 0.78) break;
  }
  g.fillText(print.title, PW / 2, PH * 0.79);
  g.fillStyle = soft;
  g.font = '700 30px "Inter Variable", sans-serif';
  g.fillText(print.foot, PW / 2, PH * 0.84);
  // FinStats, down the left side, in the accent.
  g.save();
  g.translate(px(-W + 0.12), py(-0.35));
  g.rotate(-Math.PI / 2);
  g.textAlign = 'left';
  g.fillStyle = green;
  g.font = '900 54px "Outfit Variable", sans-serif';
  g.fillText('FINSTATS', 0, 0);
  g.restore();
  // Through the pouch: the hang hole in the seal, the notch where the tear starts.
  g.globalCompositeOperation = 'destination-out';
  g.beginPath();
  g.arc(px(-W + 0.12), py(H - SEAL_TOP * 0.5), PW * 0.028, 0, Math.PI * 2);
  g.fill();
  g.beginPath();
  g.moveTo(0, py(CUT) - PH * 0.012);
  g.lineTo(PW * 0.03, py(CUT));
  g.lineTo(0, py(CUT) + PH * 0.012);
  g.fill();
  g.globalCompositeOperation = 'source-over';
  return c;
}

/**
 * Draw the pack on `canvas`. `onOpen()` is called once when it is torn open. Returns { tearTo(k), release(), unzip(ms),
 * lean(x, y), open(), destroy() }, or null without WebGL (the caller keeps its flat pack).
 */
export function createPack(canvas, { print, reducedMotion = false, pace = null, onOpen = () => {} } = {}) {
  const gl = canvas.getContext('webgl', { antialias: true, alpha: true, premultipliedAlpha: true });
  if (!gl) return null;
  const compile = (vs, fs) => {
    const sh = (type, src) => { const s = gl.createShader(type); gl.shaderSource(s, src); gl.compileShader(s); if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(s) || 'shader'); return s; };
    const p = gl.createProgram();
    gl.attachShader(p, sh(gl.VERTEX_SHADER, vs));
    gl.attachShader(p, sh(gl.FRAGMENT_SHADER, fs));
    gl.linkProgram(p);
    if (!gl.getProgramParameter(p, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(p) || 'link');
    return p;
  };
  let prog, glowProg;
  try { prog = compile(VERT, FRAG); glowProg = compile(GLOW_VERT, GLOW_FRAG); } catch (e) { console.warn('story pack:', e); return null; }

  const mesh = (m) => {
    const vb = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, vb);
    gl.bufferData(gl.ARRAY_BUFFER, m.pos, gl.STATIC_DRAW);
    const ib = gl.createBuffer();
    gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, ib);
    gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, m.idx, gl.STATIC_DRAW);
    return { vb, ib, n: m.idx.length };
  };
  const pouch = mesh(grid(-W, W, -H, CUT, 60, 90));
  const strip = mesh(grid(-W, W, CUT, H, 60, 10));
  const quad = gl.createBuffer();
  gl.bindBuffer(gl.ARRAY_BUFFER, quad);
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW);

  // Asked for once: asking the driver again at every frame waits for it every time.
  const places = new Map([[prog, {}], [glowProg, {}]]);
  const U = (p, n) => { const of = places.get(p); return n in of ? of[n] : (of[n] = gl.getUniformLocation(p, n)); };
  const aPos = gl.getAttribLocation(prog, 'aPos'), aCorner = gl.getAttribLocation(glowProg, 'aCorner');
  const probe = document.createElement('span');
  probe.style.display = 'none';
  canvas.after(probe);
  const hot = tokenColour(probe, '--story-violet-3');
  gl.useProgram(prog);
  gl.uniform3fv(U(prog, 'uBack'), tokenColour(probe, '--story-stage'));
  gl.uniform3fv(U(prog, 'uHot'), hot);
  gl.uniform3fv(U(prog, 'uRimA'), tokenColour(probe, '--story-violet-1'));
  gl.uniform3fv(U(prog, 'uRimB'), tokenColour(probe, '--story-teal-1'));
  gl.uniform1f(U(prog, 'uHasPrint'), 0);
  gl.useProgram(prog);
  printTexture(probe, print).then((c) => {
    probe.remove();
    const tex = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_2D, tex);
    gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, c);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    gl.useProgram(prog);
    gl.uniform1i(U(prog, 'uPrint'), 0);
    gl.uniform1f(U(prog, 'uHasPrint'), 1);
  });

  const st = { tear: 0, tearTo: 0, gone: 0, opened: false, openedAt: 0, lean: [0, 0], leanTo: [0, 0], spot: 0, spotTo: 0, rad: 0, unzipping: false };
  let raf = 0, alive = true;
  const t0 = performance.now();

  function size() {
    const dpr = Math.min(pace ? pace.now.dpr : 2, window.devicePixelRatio || 1);
    const w = Math.max(1, Math.round(canvas.clientWidth * dpr)), hh = Math.max(1, Math.round(canvas.clientHeight * dpr));
    if (canvas.width !== w || canvas.height !== hh) { canvas.width = w; canvas.height = hh; }
    gl.viewport(0, 0, canvas.width, canvas.height);
  }
  function frame() {
    if (!alive) return;
    // One clock for everything here: the page's, the one the opening is timed on.
    const now = performance.now();
    const k = (now - t0) / 1000;
    st.tear += (st.tearTo - st.tear) * (st.unzipping ? 1 : 0.22);
    // After the tear, on a clock: the strip flies (0 to 1 s) and the pouch drops away (from 1 s); the cards are the
    // page's own (story.js), rising out of it and fanning out.
    const ot = st.opened ? (now - st.openedAt) / 1000 * (reducedMotion ? 10 : 1) : 0;
    const clamp01 = (x) => Math.max(0, Math.min(1, x));
    const easeIn = (x) => x * x * x;
    if (st.opened) { st.gone = clamp01(ot / 1.0); st.rad = Math.max(0, 1 - ot / 2.2); }
    const drop = easeIn(clamp01((ot - 1.0) / 0.9));
    st.spot += (st.spotTo - st.spot) * 0.2;
    st.lean[0] += (st.leanTo[0] - st.lean[0]) * 0.08;
    st.lean[1] += (st.leanTo[1] - st.lean[1]) * 0.08;
    const sway = reducedMotion ? 0 : 1;
    size();
    // The canvas is 1.8 times the pack's box (app.css), so the camera sees 1.8 times as far, and the pack keeps its size.
    const proj = perspective(2 * Math.atan(1.8 * Math.tan(0.31)), canvas.width / canvas.height, 0.1, 20);
    const axNow = (-4 + Math.sin(k * 0.8) * 2.5 * sway + st.lean[1]) * Math.PI / 180, ayNow = (-16 + Math.sin(k * 0.55) * 7 * sway + st.lean[0]) * Math.PI / 180;
    st.ax = axNow;
    st.ay = ayNow;
    st.aspect = canvas.width / canvas.height;
    const model = mul(rotX(axNow), rotY(ayNow));
    const mv = mul(translate(0, -0.2 + Math.sin(k * 1.1) * 0.015 * sway, -3.3), mul(model, rotZ(Math.sin(k * 0.7) * 0.015 * sway)));

    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
    gl.enable(gl.DEPTH_TEST);
    gl.disable(gl.BLEND);
    gl.useProgram(prog);
    gl.uniformMatrix4fv(U(prog, 'uProj'), false, proj);
    const pouchMv = drop > 0 ? mul(mv, mul(translate(0, -drop * 3.4, -drop * 0.4), rotX(drop * 0.5))) : mv;
    gl.uniformMatrix4fv(U(prog, 'uMV'), false, pouchMv);
    gl.uniform1f(U(prog, 'uTear'), st.tear);
    gl.uniform1f(U(prog, 'uGone'), st.gone);
    gl.uniform1f(U(prog, 'uSpot'), st.spot);
    gl.uniform1f(U(prog, 'uTime'), k);
    for (const [m, isStrip] of [[pouch, 0], [strip, 1]]) {
      if (isStrip && st.gone >= 1) continue;
      if (isStrip) { gl.enable(gl.BLEND); gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA); }
      gl.uniform1f(U(prog, 'uStrip'), isStrip);
      gl.bindBuffer(gl.ARRAY_BUFFER, m.vb);
      gl.enableVertexAttribArray(aPos);
      gl.vertexAttribPointer(aPos, 3, gl.FLOAT, false, 0, 0);
      gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, m.ib);
      gl.drawElements(gl.TRIANGLES, m.n, gl.UNSIGNED_SHORT, 0);
    }
    gl.disableVertexAttribArray(aPos);

    // The glows, added over everything.
    gl.disable(gl.DEPTH_TEST);
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.ONE, gl.ONE);
    gl.useProgram(glowProg);
    gl.uniformMatrix4fv(U(glowProg, 'uProj'), false, proj);
    gl.uniformMatrix4fv(U(glowProg, 'uMV'), false, mv);
    gl.bindBuffer(gl.ARRAY_BUFFER, quad);
    gl.enableVertexAttribArray(aCorner);
    gl.vertexAttribPointer(aCorner, 2, gl.FLOAT, false, 0, 0);
    const glow = (at, sz, power) => {
      if (power <= 0.01) return;
      gl.uniform3fv(U(glowProg, 'uAt'), at);
      gl.uniform1f(U(glowProg, 'uSize'), sz);
      gl.uniform1f(U(glowProg, 'uPower'), power);
      gl.uniform3fv(U(glowProg, 'uCol'), hot);
      gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
    };
    glow([-W + st.tear * 2 * W, CUT, 0.03], 0.42, st.spot * 1.1);
    glow([0, CUT + 0.3 - drop * 3.4, 0], 1.3, st.rad * 0.9);
    gl.disableVertexAttribArray(aCorner);
    raf = requestAnimationFrame(frame);
  }
  raf = requestAnimationFrame(frame);

  function open() {
    if (st.opened) return;
    st.opened = true;
    st.openedAt = performance.now();
    st.tearTo = 1;
    st.spotTo = 0;
    st.rad = 1;
    onOpen();
  }
  // Unzipped without a finger: the hot spot runs the length of the seal, slow to start, quick in the middle, easing
  // into the end, and then the strip is thrown off.
  function unzip(ms = 1300) {
    if (st.opened || st.unzipping) return;
    st.unzipping = true;
    st.spotTo = 1;
    const from = st.tear, t1 = performance.now();
    const step = (now) => {
      if (!alive) return;
      // A frame's time can be before the tap that asked for it.
      const k = Math.max(0, Math.min(1, (now - t1) / (reducedMotion ? 1 : ms)));
      const e = k < 0.5 ? 4 * k * k * k : 1 - Math.pow(-2 * k + 2, 3) / 2;
      st.tearTo = from + (1 - from) * e;
      if (k < 1) requestAnimationFrame(step); else { st.unzipping = false; open(); }
    };
    requestAnimationFrame(step);
  }

  return {
    /** How far the seal is cut, 0..1, as the finger slides; past most of the way it finishes by itself. */
    tearTo(k) { if (st.opened || st.unzipping) return; st.spotTo = 1; st.tearTo = Math.max(0, Math.min(1, k)); if (k >= 0.82) unzip(260); },
    /** Let go before the end: the spot goes out and the strip springs back, sealed again. */
    release() { if (!st.opened && !st.unzipping) { st.tearTo = 0; st.spotTo = 0; } },
    unzip,
    lean(x, y) { st.leanTo = [x * 24, -y * 14]; },
    open,
    get opened() { return st.opened; },
    destroy() {
      alive = false;
      cancelAnimationFrame(raf);
      const lose = gl.getExtension('WEBGL_lose_context');
      if (lose) lose.loseContext();
    },
  };
}
