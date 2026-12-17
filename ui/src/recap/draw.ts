// What the story's drawings have in common: the three in WebGL (backdrop.ts, cube.ts, pack.ts) and the card to keep
// (share.ts). Their colours are the --story-* tokens, read through the browser, so a token stays the only place a colour is
// written, whatever it is written with.

export type Colour = [red: number, green: number, blue: number];

/** A WebGL drawing on `canvas`, or null where the browser has none: the story then shows what it can without. */
export function drawOn(canvas: HTMLCanvasElement, options: WebGLContextAttributes): WebGLRenderingContext | null {
  return canvas.getContext('webgl', options) as WebGLRenderingContext | null;
}

/** The program of a pair of shaders. Throws what the driver says is wrong with them. */
export function makeProgram(gl: WebGLRenderingContext, vertex: string, fragment: string): WebGLProgram {
  const shader = (type: number, source: string) => {
    const made = gl.createShader(type)!;
    gl.shaderSource(made, source);
    gl.compileShader(made);
    if (!gl.getShaderParameter(made, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(made) || 'shader');
    return made;
  };
  const program = gl.createProgram()!;
  gl.attachShader(program, shader(gl.VERTEX_SHADER, vertex));
  gl.attachShader(program, shader(gl.FRAGMENT_SHADER, fragment));
  gl.linkProgram(program);
  if (!gl.getProgramParameter(program, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(program) || 'link');
  return program;
}

/** A program's uniforms by name. Each is asked for once: asking the driver again at every frame waits for it every time. */
export function uniformsOf(gl: WebGLRenderingContext, program: WebGLProgram) {
  const known = new Map<string, WebGLUniformLocation | null>();
  return (name: string) => {
    if (!known.has(name)) known.set(name, gl.getUniformLocation(program, name));
    return known.get(name)!;
  };
}

/** One triangle that covers the whole canvas, for a shader that draws everything by itself. */
export function coverCanvas(gl: WebGLRenderingContext, program: WebGLProgram): void {
  gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
  const corner = gl.getAttribLocation(program, 'p');
  gl.enableVertexAttribArray(corner);
  gl.vertexAttribPointer(corner, 2, gl.FLOAT, false, 0, 0);
}

/** Gives the drawing's memory back now: a browser keeps only a few at a time, and would take one still in use. */
export const letGo = (gl: WebGLRenderingContext) => gl.getExtension('WEBGL_lose_context')?.loseContext();

/** The story's colours, as the browser works them out: `css('stage')` is --story-stage. */
export interface Palette {
  css: (name: string) => string;
  /** The same as three numbers from 0 to 1, as a shader takes them. */
  colour: (name: string) => Colour;
}

/** Reads colours in `inside`, through an element nobody sees that is gone again when `read` is done. */
export function readPalette<T>(inside: Element, read: (palette: Palette) => T): T {
  const probe = document.createElement('span');
  probe.style.display = 'none';
  inside.append(probe);
  const css = (name: string) => {
    probe.style.color = `var(--story-${name})`;
    return getComputedStyle(probe).color;
  };
  const colour = (name: string) =>
    (css(name).match(/[\d.]+/g) ?? ['0', '0', '0']).slice(0, 3).map((part) => Number(part) / 255) as Colour;
  try { return read({ css, colour }); } finally { probe.remove(); }
}

/** A picture that can be drawn on a canvas, or null when there is none to be had. */
export function loadPicture(src: string | null): Promise<HTMLImageElement | null> {
  if (!src) return Promise.resolve(null);
  return new Promise((resolve) => {
    const picture = new Image();
    picture.onload = () => resolve(picture);
    picture.onerror = () => resolve(null);
    picture.src = src;
  });
}
