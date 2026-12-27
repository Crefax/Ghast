/// <reference lib="dom" />
/**
 * Rain and snow: every block column within ten blocks of the camera whose biome has it gets one upright quad, from the
 * ground (the first cell above everything that stops rain) or ten blocks below the camera to ten above it, turned
 * towards the camera's column, the farther the fainter. The textures run down it, each column with a pace of its own.
 */
import { JavaRandom } from '../world/rng.js';
import { AIR_FRAGMENT, AIR_VERTEX, joinAir } from './air.js';
import type { Env } from './env.js';
import type { Frame, Renderer } from './frame.js';
import { compile, uniforms, type Uniforms } from './gl.js';
import { toneAt } from './light-tone.js';
import { pictureTexture, type Pictures } from './pictures.js';
import type { Rgb } from './world-look.js';

/** The ground by chunk "cx,cz": y of the first cell above everything that stops rain and the biome there, by x + 16 z. */
export interface WeatherColumns { get(key: string): { top: ArrayLike<number>; biomes: ArrayLike<number> } | undefined }

export type Precipitation = 'rain' | 'snow' | null;
/** What falls on a place; a `WorldLook` is one. */
export interface Climates { precipitation(biome: number, x: number, y: number, z: number): Precipitation }

/** How far around the camera it falls, blocks. */
const RADIUS = 10;
/** Floats of a vertex: position (relative to the camera), texture, colour and alpha. */
export const FLOATS = 9;
/** Floats of a quad: four vertices. */
export const QUAD = 4 * FLOATS;

/** What is random about a column, by the game's own dice: worked out once and kept for the columns around. */
class Paces {
  private readonly x = new Int32Array(1024).fill(0x7fffffff);
  private readonly z = new Int32Array(1024);
  /** By column: the speed of its rain, then place and drift of its snow, across and down. */
  readonly dice = new Float64Array(1024 * 5);
  private readonly random = new JavaRandom();
  private spare = NaN;

  /** Where in `dice` the column's numbers are. */
  at(x: number, z: number): number {
    const i = (x & 31) + 32 * (z & 31), o = i * 5;
    if (this.x[i] === x && this.z[i] === z) return o;
    this.x[i] = x; this.z[i] = z;
    const seed = (Math.imul(Math.imul(x, x), 3121) + Math.imul(x, 45238971)) ^ (Math.imul(Math.imul(z, z), 418711) + Math.imul(z, 13761)), r = this.random, { dice } = this;
    r.setSeed(seed >> 31, seed);
    dice[o] = (r.next32() >>> 8) / 0x1000000;
    r.setSeed(seed >> 31, seed);
    this.spare = NaN;
    dice[o + 1] = r.nextDouble(); dice[o + 2] = this.gauss();
    dice[o + 3] = r.nextDouble(); dice[o + 4] = this.gauss();
    return o;
  }

  /** java.util.Random's nextGaussian: they come in pairs. */
  private gauss(): number {
    if (!Number.isNaN(this.spare)) { const v = this.spare; this.spare = NaN; return v; }
    for (;;) {
      const a = 2 * this.random.nextDouble() - 1, b = 2 * this.random.nextDouble() - 1, s = a * a + b * b;
      if (s >= 1 || s === 0) continue;
      const k = Math.sqrt((-2 * Math.log(s)) / s);
      this.spare = b * k;
      return a * k;
    }
  }
}
const paces = new Paces();

/** What falls in a picture. */
export interface Falling {
  columns: WeatherColumns;
  climates: Climates;
  camera: { x: number; y: number; z: number };
  /** The world's age in ticks, with its fraction. */
  time: number;
  /** Strength 0..1. */
  rain: number;
  /** The light at a place, sky << 4 | block, and what it looks like (light-tone.ts). */
  light(x: number, y: number, z: number): number;
  tones: Uint8Array;
  /** 1.8.9, 1.12.2, 1.16.5, 26.x. */
  era: 'upward' | 'older' | 'classic' | 'modern';
}

const color: Rgb = [0, 0, 0];

/** Fills `rain` and `snow` with quads (bottom left, bottom right, top right, top left); how many floats each got. */
export function weatherQuads(rain: Float32Array, snow: Float32Array, f: Falling, radius = RADIUS): { rain: number; snow: number } {
  const { camera: cam, era } = f, modern = era === 'modern', bx = Math.floor(cam.x), by = Math.floor(cam.y), bz = Math.floor(cam.z);
  const ticks = Math.floor(f.time), part = f.time - ticks, down = -((ticks & 511) + part) / 512;
  let nr = 0, ns = 0;
  // chunk by chunk: one look-up per chunk, not one per block column
  for (let cz = (bz - radius) >> 4; cz * 16 <= bz + radius; cz++) for (let cx = (bx - radius) >> 4; cx * 16 <= bx + radius; cx++) {
    const col = f.columns.get(`${cx},${cz}`);
    if (!col) continue;
    const z1 = Math.min(cz * 16 + 15, bz + radius), x1 = Math.min(cx * 16 + 15, bx + radius);
    for (let z = Math.max(cz * 16, bz - radius); z <= z1; z++) for (let x = Math.max(cx * 16, bx - radius); x <= x1; x++) {
      const i = (x & 15) + 16 * (z & 15), top = col.top[i], y0 = Math.max(by - radius, top), y1 = Math.max(by + radius, top);
      // (the camera's own column has no side to turn to it)
      if (y0 === y1 || (x === bx && z === bz)) continue;
      const kind = f.climates.precipitation(col.biomes[i], x, modern ? by : y0, z);
      if (!kind) continue;
      const wet = kind === 'rain', dice = paces.at(x, z), dx = x + 0.5 - cam.x, dz = z + 0.5 - cam.z, far = (dx * dx + dz * dz) / (radius * radius);
      const alpha = (wet ? 1 : 0.8) + ((0.5 - (wet ? 1 : 0.8)) * (modern ? Math.min(1, far) : far));
      if (alpha <= 0) continue;
      let u = 0, v: number;
      if (wet) {
        const hash = (Math.imul(Math.imul(x, x), 3121) + Math.imul(x, 45238971) + Math.imul(Math.imul(z, z), 418711) + Math.imul(z, 13761)) | 0;
        const at = modern ? (ticks & 131071) + (hash & 255) : (ticks + hash) & 31;
        v = (-(at + part) / 32) * (3 + paces.dice[dice]) % 32;
      } else {
        const time = (modern ? ticks & 131071 : ticks) + part;
        u = (paces.dice[dice + 1] + time * 0.01 * paces.dice[dice + 2]) % 1;
        v = (down + paces.dice[dice + 3] + time * 0.001 * paces.dice[dice + 4]) % 1;
      }
      const light = f.light(x, Math.max(by, top), z);
      let sky = light >> 4, block = light & 15;
      if (!wet) { sky = (sky * 3 + 15) >> 2; block = Math.min(15, (block * (era === 'classic' ? 9 : 3) + 15) >> 2); } // (nine: 1.16.5 multiplies twice)
      toneAt(f.tones, sky, block, color);
      // across the line from the camera's column to this one
      const across = Math.hypot(x - bx, z - bz), sx = -(z - bz) / across / 2, sz = (x - bx) / across / 2;
      const out = wet ? rain : snow;
      let n = wet ? nr : ns;
      if (n + QUAD > out.length) continue;
      const upward = era === 'upward', low = (upward ? y0 * 0.25 - v : y1 * 0.25 + v), high = (upward ? y1 * 0.25 - v : y0 * 0.25 + v);
      for (let c = 0; c < 4; c++) {
        const right = c === 1 || c === 2, up = c > 1;
        out[n++] = right ? dx + sx : dx - sx; out[n++] = (up ? y1 : y0) - cam.y; out[n++] = right ? dz + sz : dz - sz;
        out[n++] = right ? u + 1 : u; out[n++] = up ? high : low;
        out[n++] = color[0]; out[n++] = color[1]; out[n++] = color[2]; out[n++] = alpha * f.rain;
      }
      if (wet) nr = n; else ns = n;
    }
  }
  return { rain: nr, snow: ns };
}

const VS = `#version 300 es
precision highp float;
layout(location=0) in vec3 a_pos;
layout(location=1) in vec2 a_uv;
layout(location=2) in vec4 a_color;
uniform mat4 u_viewProj;
out vec2 v_uv;
out vec4 v_color;
out vec2 v_air;
${AIR_VERTEX}
void main() {
  gl_Position = u_viewProj * vec4(a_pos, 1.0);
  v_uv = a_uv;
  v_color = a_color;
  v_air = airDistance(a_pos);
}`;
const FS = `#version 300 es
precision highp float;
uniform sampler2D u_texture;
in vec2 v_uv;
in vec4 v_color;
in vec2 v_air;
out vec4 o_color;
${AIR_FRAGMENT}
void main() {
  vec4 t = texture(u_texture, v_uv) * v_color;
  if (t.a < 0.1) discard;
  o_color = vec4(inAir(t.rgb, v_air), t.a);
}`;

/** Everything that can fall at once. */
const MOST = (2 * RADIUS + 1) ** 2;
const OPEN = (): number => 0xf0;

export class Weather implements Renderer {
  private readonly program: WebGLProgram;
  private readonly u: Uniforms;
  private readonly vao: WebGLVertexArrayObject;
  private readonly buffer: WebGLBuffer;
  private readonly index: WebGLBuffer;
  private readonly rain = { data: new Float32Array(MOST * QUAD), floats: 0, texture: null as WebGLTexture | null };
  private readonly snow = { data: new Float32Array(MOST * QUAD), floats: 0, texture: null as WebGLTexture | null };
  /** The light at a place, sky << 4 | block: the page gives it (world/box.ts); until then the open sky. */
  light: (x: number, y: number, z: number) => number = OPEN;

  /** (Nothing falls before {@link use}.) */
  constructor(private readonly gl: WebGL2RenderingContext, private readonly columns: WeatherColumns) {
    this.program = compile(gl, VS, FS);
    joinAir(gl, this.program);
    this.u = uniforms(gl, this.program, ['u_viewProj', 'u_texture']);
    this.vao = gl.createVertexArray()!;
    this.buffer = gl.createBuffer()!;
    this.index = gl.createBuffer()!;
    gl.bindVertexArray(this.vao);
    gl.bindBuffer(gl.ARRAY_BUFFER, this.buffer);
    [3, 2, 4].forEach((size, i) => { gl.enableVertexAttribArray(i); gl.vertexAttribPointer(i, size, gl.FLOAT, false, FLOATS * 4, [0, 12, 20][i]); });
    const index = new Uint16Array(MOST * 6);
    for (let i = 0; i < MOST; i++) index.set([i * 4, i * 4 + 1, i * 4 + 2, i * 4, i * 4 + 2, i * 4 + 3], i * 6);
    gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, this.index);
    gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, index, gl.STATIC_DRAW);
    gl.bindVertexArray(null);
  }

  /** The rain and snow of a version, instead of the ones before. */
  use(p: Pictures): void {
    for (const [fall, img] of [[this.rain, p.rain], [this.snow, p.snow]] as const) {
      if (fall.texture) this.gl.deleteTexture(fall.texture);
      fall.texture = pictureTexture(this.gl, img, true);
    }
  }

  prepare(f: Frame): void {
    const { rain, snow } = this, { env } = f;
    rain.floats = snow.floats = 0;
    if (!f.self || env.rain <= 0) return;
    const n = weatherQuads(rain.data, snow.data, {
      columns: this.columns, climates: env.look, camera: f.cam, time: env.time, rain: env.rain, light: this.light, tones: env.tones, era: eraOf(env),
    });
    rain.floats = n.rain; snow.floats = n.snow;
  }

  draw(f: Frame): void {
    const { gl } = this;
    if (!this.rain.floats && !this.snow.floats) return;
    gl.useProgram(this.program);
    gl.uniformMatrix4fv(this.u.u_viewProj, false, f.viewProj);
    gl.uniform1i(this.u.u_texture, 0);
    gl.activeTexture(gl.TEXTURE0);
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA);
    gl.depthMask(false);
    gl.disable(gl.CULL_FACE);
    gl.bindVertexArray(this.vao);
    gl.bindBuffer(gl.ARRAY_BUFFER, this.buffer);
    for (const w of [this.rain, this.snow]) {
      if (!w.floats || !w.texture) continue;
      gl.bufferData(gl.ARRAY_BUFFER, w.data.subarray(0, w.floats), gl.STREAM_DRAW);
      gl.bindTexture(gl.TEXTURE_2D, w.texture);
      gl.drawElements(gl.TRIANGLES, (w.floats / QUAD) * 6, gl.UNSIGNED_SHORT, 0);
    }
    gl.bindVertexArray(null);
    gl.depthMask(true);
    gl.disable(gl.BLEND);
  }

  dispose(): void {
    const { gl } = this;
    gl.deleteProgram(this.program);
    gl.deleteVertexArray(this.vao);
    gl.deleteBuffer(this.buffer); gl.deleteBuffer(this.index);
    this.use({});
  }
}

/** 1.8.9 has the pictures of rain and snow the other way up. */
const eraOf = ({ modern, look: { profile } }: Env): Falling['era'] => (modern ? 'modern' : profile.family === 'classic' ? 'classic' : profile.from < 9 ? 'upward' : 'older');
