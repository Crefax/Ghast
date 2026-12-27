/** WebGL2 helpers: programs, and the shader parts every renderer shares (light and fog). */
import { joinAir } from './air.js';

/**
 * Texture units with what many programs read, bound once per picture (app.ts): the lightmap, and the sky that far blocks
 * fade into. `compile` connects every program that has these samplers. Renderers use the units below.
 */
export const SHARED_UNITS = { u_lightmap: 15, u_sky: 14 } as const;

/**
 * No shader may have a `flat` varying. Metal takes it from the first corner of a triangle and WebGL from the last, so on
 * an iPhone and in Safari ANGLE writes new indices for every single draw call, into memory of their own: with the
 * terrain's some hundred calls per picture the browser ended the page within seconds. What is the same at all corners
 * goes as a float, and whole numbers are rounded in the fragment shader.
 */
export function compile(gl: WebGL2RenderingContext, vs: string, fs: string): WebGLProgram {
  const sh = (type: number, src: string) => {
    const s = gl.createShader(type)!;
    gl.shaderSource(s, src);
    gl.compileShader(s);
    if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(`shader: ${gl.getShaderInfoLog(s)}`);
    return s;
  };
  const p = gl.createProgram()!;
  gl.attachShader(p, sh(gl.VERTEX_SHADER, vs));
  gl.attachShader(p, sh(gl.FRAGMENT_SHADER, fs));
  gl.linkProgram(p);
  if (!gl.getProgramParameter(p, gl.LINK_STATUS)) throw new Error(`program: ${gl.getProgramInfoLog(p)}`);
  joinAir(gl, p);
  gl.useProgram(p);
  for (const [name, unit] of Object.entries(SHARED_UNITS)) { const at = gl.getUniformLocation(p, name); if (at) gl.uniform1i(at, unit); }
  return p;
}

export type Uniforms = Record<string, WebGLUniformLocation | null>;
export function uniforms(gl: WebGL2RenderingContext, p: WebGLProgram, names: string[]): Uniforms {
  const out: Uniforms = {};
  for (const n of names) out[n] = gl.getUniformLocation(p, n);
  return out;
}

/** Light: `lightOf` takes the levels as 0..1 and looks their colour up in the lightmap (lightmap.ts). */
export const LIGHT = `
uniform sampler2D u_lightmap;
vec3 lightOf(float sky, float block) { return textureLod(u_lightmap, (vec2(block, sky) * 15.0 + 0.5) / 16.0, 0.0).rgb; }
`;

/**
 * Writes into a buffer the GPU may still be drawing from. For a `bufferSubData` into such a buffer a driver may wait or
 * copy all of it, and some hundred meshes go into buffers of ten megabytes. So the data goes into a small buffer of its
 * own, and the GPU copies it over.
 */
export class Upload {
  /** WebGL copies only between buffers of one kind: one for vertices, one for indices. */
  private readonly own = new Map<number, WebGLBuffer>();

  constructor(private readonly gl: WebGL2RenderingContext) {}

  /** `n` numbers of `data` from `from` on, to the byte `at` of `buffer`, which is a `target`. No vertex array may be bound. */
  write(target: number, buffer: WebGLBuffer | null, at: number, data: Uint32Array | Uint8Array, from = 0, n = data.length - from): void {
    if (!n) return;
    const { gl } = this;
    let own = this.own.get(target);
    if (!own) this.own.set(target, own = gl.createBuffer()!);
    gl.bindBuffer(target, own);
    gl.bufferData(target, data, gl.STREAM_DRAW, from, n);
    gl.bindBuffer(gl.COPY_READ_BUFFER, own);
    gl.bindBuffer(gl.COPY_WRITE_BUFFER, buffer);
    gl.copyBufferSubData(gl.COPY_READ_BUFFER, gl.COPY_WRITE_BUFFER, 0, at, n * data.BYTES_PER_ELEMENT);
    gl.bindBuffer(gl.COPY_READ_BUFFER, null);
    gl.bindBuffer(gl.COPY_WRITE_BUFFER, null);
    gl.bindBuffer(target, null);
  }

  dispose(): void { for (const b of this.own.values()) this.gl.deleteBuffer(b); this.own.clear(); }
}
