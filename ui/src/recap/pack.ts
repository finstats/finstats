// The top-five card pack, as a real 3D object: a glossy heat-sealed pouch, drawn as meshes in WebGL. The body swells
// like a pillow between crimped seals and side seams, with a few creases; a hang hole and a tear notch are cut through
// it; studio light slides over its gloss as it turns. Its top strip is a mesh of its own: as the seal is cut, a hot spot
// running along it, the strip curls up behind the cut, and at the end it is torn off and thrown away while light rises
// from the open top, and the pouch drops away (the cards are the page's own, scenes/pack.tsx). Slide a finger along the
// top to cut it (let go early and it seals again); a tap unzips it by itself.

import { type Colour, drawOn, letGo, makeProgram, type Palette, readPalette, uniformsOf } from './draw';
import type { Pace } from './pace';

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

// Whole numbers, so that squares side by side agree on the corner they share (see backdrop.ts).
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

// ---------------------------------------------------------------- matrices, column by column
type Matrix = Float32Array;
const clamped = (k: number) => Math.max(0, Math.min(1, k));

const multiply = (a: Matrix, b: Matrix): Matrix => {
  const product = new Float32Array(16);
  for (let column = 0; column < 4; column++) {
    for (let row = 0; row < 4; row++) {
      for (let k = 0; k < 4; k++) product[column * 4 + row]! += a[k * 4 + row]! * b[column * 4 + k]!;
    }
  }
  return product;
};
const perspective = (angle: number, aspect: number, near: number, far: number): Matrix => {
  const f = 1 / Math.tan(angle / 2), depth = 1 / (near - far);
  return new Float32Array([f / aspect, 0, 0, 0, 0, f, 0, 0, 0, 0, (far + near) * depth, -1, 0, 0, 2 * far * near * depth, 0]);
};
const translate = (x: number, y: number, z: number): Matrix =>
  new Float32Array([1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, x, y, z, 1]);
const rotateX = (angle: number): Matrix => {
  const c = Math.cos(angle), s = Math.sin(angle);
  return new Float32Array([1, 0, 0, 0, 0, c, s, 0, 0, -s, c, 0, 0, 0, 0, 1]);
};
const rotateY = (angle: number): Matrix => {
  const c = Math.cos(angle), s = Math.sin(angle);
  return new Float32Array([c, 0, -s, 0, 0, 1, 0, 0, s, 0, c, 0, 0, 0, 0, 1]);
};
const rotateZ = (angle: number): Matrix => {
  const c = Math.cos(angle), s = Math.sin(angle);
  return new Float32Array([c, s, 0, 0, -s, c, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]);
};

// ---------------------------------------------------------------- the meshes
interface Grid { corners: Float32Array<ArrayBuffer>; triangles: Uint16Array<ArrayBuffer> }

/** Both faces of a part of the pouch, its whole width from `bottom` to `top`, as a grid. */
function gridOf(bottom: number, top: number, columns: number, rows: number): Grid {
  const corners: number[] = [], triangles: number[] = [];
  for (const side of [1, -1]) {
    const first = corners.length / 3;
    for (let j = 0; j <= rows; j++) {
      for (let i = 0; i <= columns; i++) corners.push(-W + (2 * W * i) / columns, bottom + ((top - bottom) * j) / rows, side);
    }
    for (let j = 0; j < rows; j++) {
      for (let i = 0; i < columns; i++) {
        const a = first + j * (columns + 1) + i, b = a + 1, c = a + columns + 1, d = c + 1;
        triangles.push(a, b, d, a, d, c);
      }
    }
  }
  return { corners: new Float32Array(corners), triangles: new Uint16Array(triangles) };
}

// ---------------------------------------------------------------- the print
/** The words on its front, in the page's language. */
export interface Print { band: string; title: string; foot: string }

const PRINT_W = 1024, PRINT_H = Math.round(1024 * (H / W));
// From the pouch's own measures to the print's pixels.
const px = (x: number) => ((x / W) * 0.5 + 0.5) * PRINT_W;
const py = (y: number) => ((H - y) / (2 * H)) * PRINT_H;

const display = (weight: number, size: number) => `${weight} ${size}px "Outfit Variable", sans-serif`;

type PrintInks = Record<'stage' | 'ink' | 'faint' | 'violet' | 'teal' | 'lilac' | 'green', string>;
const inksOf = ({ css }: Palette): PrintInks => ({
  stage: css('stage'),
  ink: css('ink'),
  faint: css('ink-faint'),
  violet: css('violet-1'),
  teal: css('teal-1'),
  lilac: css('violet-3'),
  green: css('green-1'),
});

/** The front: a dark glossy pouch, a band in the slide's light, a big 5, the words, the seals, the hole. */
async function printOf(words: Print, inks: PrintInks): Promise<HTMLCanvasElement> {
  const canvas = document.createElement('canvas');
  canvas.width = PRINT_W;
  canvas.height = PRINT_H;
  const g = canvas.getContext('2d')!;
  await Promise.all([document.fonts.load(display(900, 300)), document.fonts.load('700 40px "Inter Variable"')]).catch(() => {});

  printBody(g, inks);
  printSeals(g, inks);

  // The band, under the seal.
  const top = py(CUT - 0.08), height = PRINT_H * 0.055;
  const band = g.createLinearGradient(0, 0, PRINT_W, 0);
  band.addColorStop(0, inks.teal);
  band.addColorStop(0.5, inks.lilac);
  band.addColorStop(1, inks.teal);
  g.fillStyle = band;
  g.fillRect(0, top, PRINT_W, height);
  g.fillStyle = inks.stage;
  g.font = display(800, 46);
  g.textAlign = 'center';
  g.textBaseline = 'middle';
  g.fillText(words.band, PRINT_W / 2, top + height / 2 + 2);

  // The big five.
  g.font = display(900, 520);
  const five = g.createLinearGradient(0, PRINT_H * 0.4, 0, PRINT_H * 0.75);
  five.addColorStop(0, inks.teal);
  five.addColorStop(1, inks.lilac);
  g.fillStyle = five;
  g.fillText('5', PRINT_W / 2, PRINT_H * 0.56);

  // What it is, whose, when. A year's title fits at 64 px; "Last 12 months on screen" is set smaller until it does too.
  g.fillStyle = inks.ink;
  for (let size = 64; size >= 32; size -= 4) {
    g.font = display(800, size);
    if (g.measureText(words.title).width <= PRINT_W * 0.78) break;
  }
  g.fillText(words.title, PRINT_W / 2, PRINT_H * 0.79);
  g.fillStyle = inks.faint;
  g.font = '700 30px "Inter Variable", sans-serif';
  g.fillText(words.foot, PRINT_W / 2, PRINT_H * 0.84);

  // FinStats, down the left side.
  g.save();
  g.translate(px(-W + 0.12), py(-0.35));
  g.rotate(-Math.PI / 2);
  g.textAlign = 'left';
  g.fillStyle = inks.green;
  g.font = display(900, 54);
  g.fillText('FINSTATS', 0, 0);
  g.restore();

  cutHoles(g);
  return canvas;
}

/** Near black, a breath of the light at the top, and streaks in the slide's colours. */
function printBody(g: CanvasRenderingContext2D, inks: PrintInks) {
  const body = g.createLinearGradient(0, 0, PRINT_W * 0.3, PRINT_H);
  body.addColorStop(0, inks.violet);
  body.addColorStop(0.18, inks.stage);
  body.addColorStop(1, inks.stage);
  g.fillStyle = body;
  g.fillRect(0, 0, PRINT_W, PRINT_H);
  g.save();
  g.globalAlpha = 0.5;
  for (let i = 0; i < 14; i++) {
    const x = PRINT_W * (0.55 + ((i * 37) % 40) / 100), y = PRINT_H * (0.35 + ((i * 53) % 55) / 100);
    const length = 60 + ((i * 29) % 90);
    g.strokeStyle = i % 2 ? inks.teal : inks.lilac;
    g.lineWidth = 3 + (i % 3);
    g.beginPath();
    g.moveTo(x, y);
    g.lineTo(x + length * 0.45, y - length);
    g.stroke();
  }
  g.restore();
}

/** The seals, bare and ridged, and the tear line: a dashed rule just under the top one. */
function printSeals(g: CanvasRenderingContext2D, inks: PrintInks) {
  for (const [top, bottom] of [[0, py(H - SEAL_TOP)], [py(-H + SEAL_BOTTOM), PRINT_H]] as const) {
    g.fillStyle = inks.stage;
    g.fillRect(0, top, PRINT_W, bottom - top);
    g.globalAlpha = 0.18;
    g.fillStyle = inks.ink;
    for (let x = 0; x < PRINT_W; x += 9) g.fillRect(x, top, 3, bottom - top);
    g.globalAlpha = 1;
  }
  g.strokeStyle = inks.faint;
  g.lineWidth = 3;
  g.setLineDash([16, 10]);
  g.beginPath();
  g.moveTo(px(-W + 0.08), py(CUT));
  g.lineTo(px(W - 0.08), py(CUT));
  g.stroke();
  g.setLineDash([]);
}

/** Through the pouch: the hang hole in the seal, and the notch where the tear starts. */
function cutHoles(g: CanvasRenderingContext2D) {
  g.globalCompositeOperation = 'destination-out';
  g.beginPath();
  g.arc(px(-W + 0.12), py(H - SEAL_TOP * 0.5), PRINT_W * 0.028, 0, Math.PI * 2);
  g.fill();
  g.beginPath();
  g.moveTo(0, py(CUT) - PRINT_H * 0.012);
  g.lineTo(PRINT_W * 0.03, py(CUT));
  g.lineTo(0, py(CUT) + PRINT_H * 0.012);
  g.fill();
  g.globalCompositeOperation = 'source-over';
}

// ---------------------------------------------------------------- the pack
export interface Pack {
  readonly opened: boolean;
  /** How far the seal is cut, from 0 to 1, as the finger slides; past most of the way it finishes by itself. */
  tearTo(share: number): void;
  /** Let go before the end: the spot goes out and the strip springs back, sealed again. */
  release(): void;
  /** Cuts itself open, without a finger. */
  unzip(ms?: number): void;
  /** Turns towards a pointer, from -0.5 to 0.5 each way. */
  lean(x: number, y: number): void;
  destroy(): void;
}

export interface PackOptions {
  print: Print;
  still: boolean;
  pace: Pace;
  /** It is torn open; told once. */
  onOpen: () => void;
}

/** A spring without a bounce: most of the way there in a few frames. */
const towards = (from: number, to: number, share: number) => from + (to - from) * share;

/** Draws the pack on `canvas`. Null without WebGL. */
export function createPack(canvas: HTMLCanvasElement, { print, still, pace, onOpen }: PackOptions): Pack | null {
  const gl = drawOn(canvas, { antialias: true, alpha: true, premultipliedAlpha: true });
  if (!gl) return null;
  let program: WebGLProgram, glowProgram: WebGLProgram;
  try {
    program = makeProgram(gl, VERT, FRAG);
    glowProgram = makeProgram(gl, GLOW_VERT, GLOW_FRAG);
  } catch (e) {
    console.warn('story pack:', e);
    return null;
  }

  const buffer = (kind: number, data: Float32Array<ArrayBuffer> | Uint16Array<ArrayBuffer>) => {
    const made = gl.createBuffer();
    gl.bindBuffer(kind, made);
    gl.bufferData(kind, data, gl.STATIC_DRAW);
    return made;
  };
  const meshOf = ({ corners, triangles }: Grid) => ({
    corners: buffer(gl.ARRAY_BUFFER, corners),
    triangles: buffer(gl.ELEMENT_ARRAY_BUFFER, triangles),
    count: triangles.length,
  });
  const pouch = meshOf(gridOf(-H, CUT, 60, 90));
  const strip = meshOf(gridOf(CUT, H, 60, 10));
  const square = buffer(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]));
  const place = gl.getAttribLocation(program, 'aPos'), corner = gl.getAttribLocation(glowProgram, 'aCorner');
  const at = uniformsOf(gl, program), atGlow = uniformsOf(gl, glowProgram);

  gl.useProgram(program);
  const { hot, inks } = readPalette(canvas.parentElement!, (palette) => {
    gl.uniform3fv(at('uBack'), palette.colour('stage'));
    gl.uniform3fv(at('uRimA'), palette.colour('violet-1'));
    gl.uniform3fv(at('uRimB'), palette.colour('teal-1'));
    return { hot: palette.colour('violet-3') as Colour, inks: inksOf(palette) };
  });
  gl.uniform3fv(at('uHot'), hot);
  gl.uniform1f(at('uHasPrint'), 0);

  let alive = true, frame = 0;
  void printOf(print, inks).then((drawn) => {
    if (!alive) return;
    gl.bindTexture(gl.TEXTURE_2D, gl.createTexture());
    gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, drawn);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    gl.useProgram(program);
    gl.uniform1i(at('uPrint'), 0);
    gl.uniform1f(at('uHasPrint'), 1);
  });

  const born = performance.now();
  /** How far it is cut, how hot the spot is, and how it leans: each follows where it is told to be. */
  const now = { tear: 0, spot: 0, leanX: 0, leanY: 0 };
  const wanted = { ...now };
  let openedAt: number | null = null, unzipping = false;

  const size = () => {
    const dpr = Math.min(pace.now.dpr, window.devicePixelRatio || 1);
    const width = Math.max(1, Math.round(canvas.clientWidth * dpr));
    const height = Math.max(1, Math.round(canvas.clientHeight * dpr));
    if (canvas.width !== width || canvas.height !== height) {
      canvas.width = width;
      canvas.height = height;
    }
    gl.viewport(0, 0, width, height);
  };

  const drawMesh = (mesh: typeof pouch, isStrip: boolean) => {
    gl.uniform1f(at('uStrip'), isStrip ? 1 : 0);
    gl.bindBuffer(gl.ARRAY_BUFFER, mesh.corners);
    gl.enableVertexAttribArray(place);
    gl.vertexAttribPointer(place, 3, gl.FLOAT, false, 0, 0);
    gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, mesh.triangles);
    gl.drawElements(gl.TRIANGLES, mesh.count, gl.UNSIGNED_SHORT, 0);
  };

  const drawGlow = (where: Colour, size: number, power: number) => {
    if (power <= 0.01) return;
    gl.uniform3fv(atGlow('uAt'), where);
    gl.uniform1f(atGlow('uSize'), size);
    gl.uniform1f(atGlow('uPower'), power);
    gl.uniform3fv(atGlow('uCol'), hot);
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
  };

  const draw = () => {
    frame = requestAnimationFrame(draw);
    // One clock for everything here: the page's, the one the opening is timed on.
    const time = performance.now(), seconds = (time - born) / 1000;
    now.tear = towards(now.tear, wanted.tear, unzipping ? 1 : 0.22);
    now.spot = towards(now.spot, wanted.spot, 0.2);
    now.leanX = towards(now.leanX, wanted.leanX, 0.08);
    now.leanY = towards(now.leanY, wanted.leanY, 0.08);
    // After the tear, on a clock: the strip flies (0 to 1 s) and the pouch drops away (from 1 s); the cards, which are the
    // page's own, rise out of it and fan out.
    const open = openedAt === null ? 0 : ((time - openedAt) / 1000) * (still ? 10 : 1);
    const gone = clamped(open), light = openedAt === null ? 0 : Math.max(0, 1 - open / 2.2);
    const drop = clamped((open - 1) / 0.9) ** 3;

    size();
    const sway = still ? 0 : 1;
    const degrees = Math.PI / 180;
    const aboutX = (-4 + Math.sin(seconds * 0.8) * 2.5 * sway + now.leanY) * degrees;
    const aboutY = (-16 + Math.sin(seconds * 0.55) * 7 * sway + now.leanX) * degrees;
    // The canvas is 1.8 times the pack's box (app.css), so the camera sees 1.8 times as far, and the pack keeps its size.
    const camera = perspective(2 * Math.atan(1.8 * Math.tan(0.31)), canvas.width / canvas.height, 0.1, 20);
    const turned = multiply(multiply(rotateX(aboutX), rotateY(aboutY)), rotateZ(Math.sin(seconds * 0.7) * 0.015 * sway));
    const stands = multiply(translate(0, -0.2 + Math.sin(seconds * 1.1) * 0.015 * sway, -3.3), turned);
    const falls = multiply(stands, multiply(translate(0, -drop * 3.4, -drop * 0.4), rotateX(drop * 0.5)));

    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
    gl.enable(gl.DEPTH_TEST);
    gl.disable(gl.BLEND);
    gl.useProgram(program);
    gl.uniformMatrix4fv(at('uProj'), false, camera);
    gl.uniformMatrix4fv(at('uMV'), false, falls);
    gl.uniform1f(at('uTear'), now.tear);
    gl.uniform1f(at('uGone'), gone);
    gl.uniform1f(at('uSpot'), now.spot);
    gl.uniform1f(at('uTime'), seconds);
    drawMesh(pouch, false);
    if (gone < 1) {
      gl.enable(gl.BLEND);
      gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
      drawMesh(strip, true);
    }
    gl.disableVertexAttribArray(place);

    // The glows, added over everything: the spot that cuts, and the light out of the open top.
    gl.disable(gl.DEPTH_TEST);
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.ONE, gl.ONE);
    gl.useProgram(glowProgram);
    gl.uniformMatrix4fv(atGlow('uProj'), false, camera);
    gl.uniformMatrix4fv(atGlow('uMV'), false, stands);
    gl.bindBuffer(gl.ARRAY_BUFFER, square);
    gl.enableVertexAttribArray(corner);
    gl.vertexAttribPointer(corner, 2, gl.FLOAT, false, 0, 0);
    drawGlow([-W + now.tear * 2 * W, CUT, 0.03], 0.42, now.spot * 1.1);
    drawGlow([0, CUT + 0.3 - drop * 3.4, 0], 1.3, light * 0.9);
    gl.disableVertexAttribArray(corner);
  };
  frame = requestAnimationFrame(draw);

  function open() {
    if (openedAt !== null) return;
    openedAt = performance.now();
    wanted.tear = 1;
    wanted.spot = 0;
    onOpen();
  }

  // The hot spot runs the length of the seal, slow to start, quick in the middle, easing into the end, and then the strip
  // is thrown off.
  function unzip(ms = 1300) {
    if (openedAt !== null || unzipping) return;
    unzipping = true;
    wanted.spot = 1;
    const from = now.tear, start = performance.now();
    const step = (time: number) => {
      if (!alive) return;
      // A frame's time can be before the tap that asked for it.
      const k = clamped((time - start) / (still ? 1 : ms));
      wanted.tear = towards(from, 1, k < 0.5 ? 4 * k ** 3 : 1 - (2 - 2 * k) ** 3 / 2);
      if (k < 1) {
        requestAnimationFrame(step);
      } else {
        unzipping = false;
        open();
      }
    };
    requestAnimationFrame(step);
  }

  return {
    get opened() { return openedAt !== null; },
    unzip,
    tearTo(share) {
      if (openedAt !== null || unzipping) return;
      wanted.spot = 1;
      wanted.tear = clamped(share);
      if (share >= 0.82) unzip(260);
    },
    release() {
      if (openedAt !== null || unzipping) return;
      wanted.tear = 0;
      wanted.spot = 0;
    },
    lean(x, y) {
      wanted.leanX = x * 24;
      wanted.leanY = -y * 14;
    },
    destroy() {
      alive = false;
      cancelAnimationFrame(frame);
      letGo(gl);
    },
  };
}
