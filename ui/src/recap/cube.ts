// The persona's cube, drawn for real: a box with rounded edges and corners, ray-marched in a WebGL shader, lit from above
// with a soft shine along its curves and an iridescent rim, each face in its own colours with an icon printed on it.
// CSS faces can only meet at a seam, which is why it is not made of them. It spins a few turns and comes to rest with
// the chosen face to the viewer, turned a little so it still reads as a cube.

import { iconSvg, type IconName } from '@/finui/icons';
import { coverCanvas, drawOn, letGo, loadPicture, makeProgram, readPalette, uniformsOf } from './draw';
import type { Pace } from './pace';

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
uniform mat3 rot;        // world to the cube's own space
uniform vec3 fa[6];      // each face's two colours
uniform vec3 fb[6];
uniform vec3 rim0; uniform vec3 rim1;
uniform sampler2D icons; // six icons side by side
uniform float hasIcons;

const float B = 0.56;    // half the box, to the start of the rounding
const float R = 0.2;     // the rounding

float box(vec3 p) { vec3 q = abs(p) - vec3(B); return length(max(q, 0.0)) + min(max(q.x, max(q.y, q.z)), 0.0) - R; }
vec3 normalAt(vec3 p) {
  vec2 e = vec2(0.0015, 0.0);
  return normalize(vec3(box(p + e.xyy) - box(p - e.xyy), box(p + e.yxy) - box(p - e.yxy), box(p + e.yyx) - box(p - e.yyx)));
}

// Which face a point of the cube is on (front, right, back, left, top, bottom) and where on it, 0..1.
void faceOf(vec3 p, out int f, out vec2 uv) {
  vec3 a = abs(p);
  float s = B + R;
  if (a.z >= a.x && a.z >= a.y) { if (p.z > 0.0) { f = 0; uv = vec2(p.x, p.y); } else { f = 2; uv = vec2(-p.x, p.y); } }
  else if (a.x >= a.y) { if (p.x > 0.0) { f = 1; uv = vec2(-p.z, p.y); } else { f = 3; uv = vec2(p.z, p.y); } }
  else { if (p.y > 0.0) { f = 4; uv = vec2(p.x, -p.z); } else { f = 5; uv = vec2(p.x, p.z); } }
  uv = uv / (2.0 * s) + 0.5;
}

vec3 pick(vec3 v[6], int i) {
  if (i == 0) return v[0]; if (i == 1) return v[1]; if (i == 2) return v[2];
  if (i == 3) return v[3]; if (i == 4) return v[4]; return v[5];
}

void main() {
  vec2 uv = (gl_FragCoord.xy * 2.0 - res) / res.y;
  vec3 ro = vec3(0.0, 0.0, 4.2);
  vec3 rd = normalize(vec3(uv, -2.6));
  vec3 o = rot * ro, d = rot * rd;
  float t = 0.0, near = 1e3;
  bool hit = false;
  for (int i = 0; i < 96; i++) {
    float h = box(o + d * t);
    near = min(near, h);
    if (h < 0.0008) { hit = true; break; }
    t += h;
    if (t > 8.0) break;
  }
  float px = 2.0 / res.y;
  if (!hit) {
    // A soft edge where the ray only grazed the cube.
    float a = 1.0 - smoothstep(0.0, px * 1.5, near);
    gl_FragColor = vec4(rim0 * a, a);
    return;
  }
  vec3 p = o + d * t;
  vec3 n = normalAt(p);
  int f; vec2 fuv;
  faceOf(p, f, fuv);
  // Each face's colour, blended across the rounding so two faces meet in a curve of colour, never a line.
  vec3 a3 = abs(p);
  vec3 w = pow(clamp((a3 - vec3(B - 0.12)) / (R + 0.12), 0.0, 1.0), vec3(2.0)) + 1e-4;
  int fx = p.x > 0.0 ? 1 : 3, fy = p.y > 0.0 ? 4 : 5, fz = p.z > 0.0 ? 0 : 2;
  float g = clamp(fuv.x * 0.55 + (1.0 - fuv.y) * 0.45, 0.0, 1.0);
  vec3 cx = mix(pick(fa, fx), pick(fb, fx), g), cy = mix(pick(fa, fy), pick(fb, fy), g), cz = mix(pick(fa, fz), pick(fb, fz), g);
  vec3 base = (cx * w.x + cy * w.y + cz * w.z) / (w.x + w.y + w.z);
  if (hasIcons > 0.5) {
    vec2 tuv = vec2((float(f) + clamp(fuv.x, 0.0, 1.0)) / 6.0, 1.0 - clamp(fuv.y, 0.0, 1.0));
    float ink = texture2D(icons, tuv).a;
    base = mix(base, base * 0.12, ink * 0.92);
  }
  // Light in the cube's own space turns with it; this light stays with the viewer.
  vec3 wn = normalize(n * rot);
  vec3 wv = -rd;
  vec3 l = normalize(vec3(-0.45, 0.75, 0.6));
  float diff = 0.5 + 0.5 * max(dot(wn, l), 0.0);
  float spec = pow(max(dot(reflect(-l, wn), wv), 0.0), 36.0) * 0.55;
  float fres = pow(1.0 - max(dot(wn, wv), 0.0), 2.6);
  vec3 col = base * diff + spec;
  col = mix(col, mix(rim0, rim1, 0.5 + 0.5 * wn.y), fres * 0.55);
  gl_FragColor = vec4(col, 1.0);
}`;

const ICON_PX = 256;

/** Six icons side by side in one texture, drawn from FinUI's SVGs. */
async function iconAtlas(names: IconName[], ink: string): Promise<HTMLCanvasElement> {
  const atlas = document.createElement('canvas');
  atlas.width = ICON_PX * names.length;
  atlas.height = ICON_PX;
  const context = atlas.getContext('2d')!;
  const margin = ICON_PX * 0.27, size = ICON_PX - 2 * margin;
  await Promise.all(names.map(async (name, i) => {
    const svg = iconSvg(name, ICON_PX)!.replace('currentColor', ink).replace('stroke-width="1.75"', 'stroke-width="2.2"');
    // A data: address, which FinStats' policy lets an image be (img-src 'self' data:); a blob: one it refuses.
    const picture = await loadPicture(`data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`);
    if (picture) context.drawImage(picture, i * ICON_PX + margin, margin, size, size);
  }));
  return atlas;
}

/** The rotation the cube is drawn at: about x, then about y, as CSS's rotateX() rotateY(), in degrees. From the world to
 *  the cube's own space, column by column, as the shader wants it. */
function rotation(aboutX: number, aboutY: number): number[] {
  const x = (aboutX * Math.PI) / 180, y = (aboutY * Math.PI) / 180;
  const cx = Math.cos(x), sx = Math.sin(x), cy = Math.cos(y), sy = Math.sin(y);
  return [
    cy, 0, sy,
    sx * sy, cx, -sx * cy,
    -cx * sy, sx, cx * cy,
  ];
}

/** Each face turned to the viewer: front, right, back, left, top, bottom. */
const FACE_TURN = [[0, 0], [0, -90], [0, 180], [0, 90], [90, 0], [-90, 0]] as const;
const FACE_COLOURS = [
  ['violet-3', 'violet-1'], ['coral-1', 'teal-2'], ['gold-1', 'coral-3'],
  ['teal-1', 'violet-1'], ['green-3', 'green-1'], ['coral-3', 'violet-2'],
] as const;

export interface Cube {
  /** Spins to rest on a face over `ms`, and floats there. */
  spin(face: number, ms: number): void;
  destroy(): void;
}

/** Draws the cube with `icons` on its faces (front, right, back, left, top, bottom). Null without WebGL. */
export function createCube(
  canvas: HTMLCanvasElement, icons: IconName[], { still, pace }: { still: boolean; pace: Pace },
): Cube | null {
  const gl = drawOn(canvas, { antialias: true, alpha: true, premultipliedAlpha: true });
  if (!gl) return null;
  let program: WebGLProgram;
  try {
    program = makeProgram(gl, VERT, FRAG);
  } catch (e) {
    console.warn('story cube:', e);
    return null;
  }
  gl.useProgram(program);
  coverCanvas(gl, program);
  const at = uniformsOf(gl, program);
  const ink = readPalette(canvas.parentElement!, ({ colour, css }) => {
    gl.uniform3fv(at('fa'), FACE_COLOURS.flatMap(([from]) => colour(from)));
    gl.uniform3fv(at('fb'), FACE_COLOURS.flatMap(([, to]) => colour(to)));
    gl.uniform3fv(at('rim0'), colour('violet-3'));
    gl.uniform3fv(at('rim1'), colour('teal-1'));
    return css('stage');
  });
  gl.uniform1f(at('hasIcons'), 0);

  let alive = true, frame = 0;
  let x = -20, y = 30;

  const size = () => {
    const dpr = Math.min(pace.now.dpr, window.devicePixelRatio || 1);
    const width = Math.max(1, Math.round(canvas.clientWidth * dpr));
    const height = Math.max(1, Math.round(canvas.clientHeight * dpr));
    if (canvas.width === width && canvas.height === height) return;
    canvas.width = width;
    canvas.height = height;
    gl.viewport(0, 0, width, height);
  };
  const draw = () => {
    size();
    gl.uniform2f(at('res'), canvas.width, canvas.height);
    gl.uniformMatrix3fv(at('rot'), false, rotation(x, y));
    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
  };
  draw();

  void iconAtlas(icons, ink).then((atlas) => {
    if (!alive) return;
    gl.bindTexture(gl.TEXTURE_2D, gl.createTexture());
    gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, atlas);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    gl.uniform1i(at('icons'), 0);
    gl.uniform1f(at('hasIcons'), 1);
    draw();
  });

  /** At rest it floats: a slow sway around where it stopped. */
  function float(start: number) {
    const restX = x, restY = y;
    const step = (now: number) => {
      const seconds = (now - start) / 1000;
      x = restX + Math.sin(seconds * 0.9) * 4;
      y = restY + Math.sin(seconds * 0.6) * 7;
      draw();
      frame = requestAnimationFrame(step);
    };
    frame = requestAnimationFrame(step);
  }

  return {
    spin(face, ms) {
      cancelAnimationFrame(frame);
      const [turnX, turnY] = FACE_TURN[face]!;
      const fromX = x, fromY = y, toX = 720 + turnX + 14, toY = 1080 + turnY - 24;
      const turnTo = (share: number) => {
        x = fromX + (toX - fromX) * share;
        y = fromY + (toY - fromY) * share;
        draw();
      };
      if (still) return turnTo(1);

      const start = performance.now();
      const step = (now: number) => {
        const k = Math.min(1, (now - start) / ms);
        turnTo(1 - (1 - k) ** 4);
        if (k < 1) frame = requestAnimationFrame(step); else float(now);
      };
      frame = requestAnimationFrame(step);
    },
    destroy() {
      alive = false;
      cancelAnimationFrame(frame);
      letGo(gl);
    },
  };
}
