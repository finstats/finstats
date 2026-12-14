// The persona's cube, drawn for real: a box with rounded edges and corners, ray-marched in a WebGL shader, lit from above
// with a soft shine along its curves and an iridescent rim, each face in its own colours with an icon printed on it.
// CSS faces can only meet at a seam, which is why it is not made of them. It spins a few turns and comes to rest with
// the chosen face to the viewer, turned a little so it still reads as a cube.
// Colours are the --story-* tokens, read through the browser; the icons are FinUI's, drawn into a texture.

import { icon } from '../dom.js';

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

function tokenColour(probe, name) {
  probe.style.color = `var(${name})`;
  return (getComputedStyle(probe).color.match(/[\d.]+/g) || ['0', '0', '0']).slice(0, 3).map((x) => Number(x) / 255);
}
function tokenCss(probe, name) { probe.style.color = `var(${name})`; return getComputedStyle(probe).color; }

/** Six icons side by side in one texture, drawn from FinUI's SVGs. */
function iconAtlas(names, ink) {
  const S = 256;
  const atlas = document.createElement('canvas');
  atlas.width = S * 6;
  atlas.height = S;
  const ctx = atlas.getContext('2d');
  const loads = names.map((name, i) => new Promise((resolve) => {
    const svg = icon(name, S);
    svg.setAttribute('xmlns', 'http://www.w3.org/2000/svg');
    svg.setAttribute('color', ink);
    svg.setAttribute('stroke-width', '2.2');
    // A data: address, which FinStats' policy lets an image be (img-src 'self' data:); a blob: one it refuses.
    const url = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(new XMLSerializer().serializeToString(svg))}`;
    const im = new Image();
    im.onload = () => { const m = S * 0.27; ctx.drawImage(im, i * S + m, m, S - 2 * m, S - 2 * m); resolve(); };
    im.onerror = () => resolve();
    im.src = url;
  }));
  return Promise.all(loads).then(() => atlas);
}

// The rotation the cube is drawn at: about x, then about y, as CSS's rotateX(a) rotateY(b), in degrees.
function rotation(ax, ay) {
  const x = (ax * Math.PI) / 180, y = (ay * Math.PI) / 180;
  const cx = Math.cos(x), sx = Math.sin(x), cy = Math.cos(y), sy = Math.sin(y);
  // M = Rx * Ry (column-major for WebGL); the shader wants world to cube space, its transpose.
  const m = [
    cy, sx * sy, -cx * sy,
    0, cx, sx,
    sy, -sx * cy, cx * cy,
  ];
  return [m[0], m[3], m[6], m[1], m[4], m[7], m[2], m[5], m[8]];
}

/** Each face turned to the viewer: front, right, back, left, top, bottom. */
const FACE_TURN = [[0, 0], [0, -90], [0, 180], [0, 90], [90, 0], [-90, 0]];
const FACE_COLOURS = [['violet-3', 'violet-1'], ['coral-1', 'teal-2'], ['gold-1', 'coral-3'], ['teal-1', 'violet-1'], ['green-3', 'green-1'], ['coral-3', 'violet-2']];

/**
 * Draw the cube on `canvas` with `names` (six icon names, in face order). `spin(face, ms)` turns it to rest on a face.
 * Null when there is no WebGL: the caller keeps its CSS cube.
 */
export function createCube(canvas, names, { reducedMotion = false, pace = null } = {}) {
  const gl = canvas.getContext('webgl', { antialias: true, alpha: true, premultipliedAlpha: true });
  if (!gl) return null;
  const sh = (type, src) => { const s = gl.createShader(type); gl.shaderSource(s, src); gl.compileShader(s); if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(s) || 'shader'); return s; };
  let prog;
  try {
    prog = gl.createProgram();
    gl.attachShader(prog, sh(gl.VERTEX_SHADER, VERT));
    gl.attachShader(prog, sh(gl.FRAGMENT_SHADER, FRAG));
    gl.linkProgram(prog);
    if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(prog) || 'link');
  } catch (e) {
    console.warn('story cube:', e);
    return null;
  }
  gl.useProgram(prog);
  const buf = gl.createBuffer();
  gl.bindBuffer(gl.ARRAY_BUFFER, buf);
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
  const loc = gl.getAttribLocation(prog, 'p');
  gl.enableVertexAttribArray(loc);
  gl.vertexAttribPointer(loc, 2, gl.FLOAT, false, 0, 0);
  // Asked for once: asking the driver again at every frame waits for it every time.
  const places = {};
  const u = (n) => (n in places ? places[n] : (places[n] = gl.getUniformLocation(prog, n)));

  const probe = document.createElement('span');
  probe.style.display = 'none';
  canvas.after(probe);
  gl.uniform3fv(u('fa'), FACE_COLOURS.flatMap(([a]) => tokenColour(probe, `--story-${a}`)));
  gl.uniform3fv(u('fb'), FACE_COLOURS.flatMap(([, b]) => tokenColour(probe, `--story-${b}`)));
  gl.uniform3fv(u('rim0'), tokenColour(probe, '--story-violet-3'));
  gl.uniform3fv(u('rim1'), tokenColour(probe, '--story-teal-1'));
  const ink = tokenCss(probe, '--story-stage');
  probe.remove();
  gl.uniform1f(u('hasIcons'), 0);
  const tex = gl.createTexture();
  iconAtlas(names, ink).then((atlas) => {
    gl.bindTexture(gl.TEXTURE_2D, tex);
    gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, atlas);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    gl.uniform1i(u('icons'), 0);
    gl.uniform1f(u('hasIcons'), 1);
    draw();
  });

  let ax = -20, ay = 30, raf = 0, alive = true, idle = 0, rest = [ax, ay];
  function size() {
    const dpr = Math.min(pace ? pace.now.dpr : 2, window.devicePixelRatio || 1);
    const w = Math.max(1, Math.round(canvas.clientWidth * dpr)), hgt = Math.max(1, Math.round(canvas.clientHeight * dpr));
    if (canvas.width !== w || canvas.height !== hgt) { canvas.width = w; canvas.height = hgt; gl.viewport(0, 0, w, hgt); }
  }
  function draw() {
    if (!alive) return;
    size();
    gl.uniform2f(u('res'), canvas.width, canvas.height);
    gl.uniformMatrix3fv(u('rot'), false, rotation(ax, ay));
    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
  }
  draw();

  // At rest it floats: a slow sway around where it stopped.
  function float(t0) {
    const step = (now) => {
      if (!alive) return;
      const k = (now - t0) / 1000;
      ax = rest[0] + Math.sin(k * 0.9) * 4;
      ay = rest[1] + Math.sin(k * 0.6) * 7;
      draw();
      idle = requestAnimationFrame(step);
    };
    idle = requestAnimationFrame(step);
  }

  return {
    /** Spin to rest on face `f` over `ms`. */
    spin(f, ms = 3200) {
      cancelAnimationFrame(raf);
      cancelAnimationFrame(idle);
      const [ex, ey] = FACE_TURN[f] || FACE_TURN[0];
      const from = [ax, ay], to = [720 + ex + 14, 1080 + ey - 24];
      rest = to;
      if (reducedMotion) { ax = to[0]; ay = to[1]; draw(); return; }
      const t0 = performance.now();
      const ease = (k) => 1 - Math.pow(1 - k, 4);
      const step = (now) => {
        if (!alive) return;
        const k = Math.min(1, (now - t0) / ms), e = ease(k);
        ax = from[0] + (to[0] - from[0]) * e;
        ay = from[1] + (to[1] - from[1]) * e;
        draw();
        if (k < 1) raf = requestAnimationFrame(step); else float(now);
      };
      raf = requestAnimationFrame(step);
    },
    destroy() {
      alive = false;
      cancelAnimationFrame(raf);
      cancelAnimationFrame(idle);
      const lose = gl.getExtension('WEBGL_lose_context');
      if (lose) lose.loseContext();
    },
  };
}
