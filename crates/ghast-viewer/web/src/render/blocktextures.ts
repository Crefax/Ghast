/// <reference lib="dom" />
/**
 * The block textures of the session's version on the GPU, from the block pack (shared/data.ts `BlockTexture`): raw
 * pixels with the version's own mipmaps. They lie in pages, one or more texture arrays per size, because a layer of an
 * array has one size and a GPU has a limited number of layers. A texture is known by one number, its page and layer
 * together, which the worker writes into every vertex.
 *
 * An animated texture has one layer, whose picture is changed on every tick that needs it.
 */
import type { BlockTexture } from '../shared/data.js';
import type { Device } from './device.js';

/** The number of a texture has 13 bits in a vertex (world/vertex.ts). */
const MAX_NUMBERS = 8192;
/** The game has four levels below the full size, also for its larger textures. */
const LEVELS = 5;

export interface Page { size: number; layers: number; /** The first so many layers are the animated ones. */ animated: number }
export interface Plan {
  pages: Page[];
  /** Layers of a page as a power of two: `number = page << shift | layer`. */
  shift: number;
  /** By texture: its number. */
  numbers: Uint16Array;
}

/** Shares the textures out to pages of at most `maxLayers` layers, the animated ones of a page first. */
export function plan(textures: ReadonlyArray<Pick<BlockTexture, 'size' | 'frames'>>, maxLayers: number): Plan {
  // (more than 2048 are never needed, and leave room for four pages)
  const shift = Math.min(11, Math.floor(Math.log2(maxLayers))), most = 1 << shift, pages: Page[] = [], numbers = new Uint16Array(textures.length);
  for (const size of [...new Set(textures.map(t => t.size))].sort((a, b) => a - b)) {
    let page: Page | null = null;
    for (const moving of [true, false]) textures.forEach((t, i) => {
      if (t.size !== size || !!t.frames !== moving) return;
      if (!page || page.layers === most) pages.push(page = { size, layers: 0, animated: 0 });
      numbers[i] = (pages.length - 1) << shift | page.layers++;
      if (moving) page.animated++;
    });
  }
  if (pages.length << shift > MAX_NUMBERS) throw new Error(`${textures.length} block textures do not fit on this GPU (${maxLayers} layers)`);
  return { pages, shift, numbers };
}

/** Bytes of a mip chain down to one pixel. */
const chainBytes = (size: number): number => { let n = 0; for (let s = size; s; s >>= 1) n += s * s * 4; return n; };

/** What an animation shows at a tick: two frames of the pack and how much of the second is mixed in. */
export function frameAt(t: Pick<BlockTexture, 'frames' | 'interpolate'>, tick: number): { frame: number; next: number; mix: number } {
  const frames = t.frames!;
  let total = 0;
  for (const [, ticks] of frames) total += ticks;
  let left = ((tick % total) + total) % total, i = 0;
  while (left >= frames[i][1]) left -= frames[i++][1];
  const next = frames[(i + 1) % frames.length][0];
  return { frame: frames[i][0], next, mix: t.interpolate && next !== frames[i][0] ? left / frames[i][1] : 0 };
}

/** The moving part of a page: its first layers, one array of pixels per level. */
interface Moving { page: number; textures: number[]; levels: Uint8Array[]; /** What each texture shows: frame, next, mix. */ shown: Float64Array }

export class BlockTextures {
  readonly plan: Plan;
  private readonly pack: Uint8Array;
  private arrays: WebGLTexture[] = [];
  private readonly moving: Moving[] = [];
  private lastTick = NaN;

  constructor(private device: Device, readonly textures: ReadonlyArray<BlockTexture>, pack: ArrayBuffer) {
    this.plan = plan(textures, device.maxLayers);
    this.pack = new Uint8Array(pack);
    this.restore(device);
  }

  /** Units of `bind`. */
  get units(): number { return this.plan.pages.length; }

  /** By texture the number a vertex names it with: the worker's `init` message has them. */
  get layers(): Uint16Array { return this.plan.numbers; }

  /**
   * GLSL for a fragment shader. `blockTexel` gives the colour (straight alpha) of texture `number` at `uv`, 0..1 over
   * it. Texels are sharp and as large as they are, their edges one pixel wide however the texture lies; far away the
   * mipmaps are used, or with `flat_` the full size.
   */
  get glsl(): string {
    const { pages, shift } = this.plan;
    return `
precision highp sampler2DArray;
${pages.map((_, i) => `uniform sampler2DArray u_blocks${i};`).join('\n')}
vec4 blockTexel(uint number, vec2 uv, bool flat_) {
  vec2 dx = dFdx(uv), dy = dFdy(uv);
  uint page = number >> ${shift}u;
  float layer = float(number & ${(1 << shift) - 1}u);
  float size = ${pages.slice(1).reduce((s, p, i) => `page == ${i + 1}u ? ${p.size}.0 : (${s})`, `${pages[0].size}.0`)};
  // the filter mixes the two texels at an edge over the width of a texel; the point moves so that it does over a pixel's
  vec2 texel = uv * size, width = max(sqrt(dx * dx + dy * dy) * size, 1e-6), edge = floor(texel + 0.5);
  vec3 at = vec3((edge + clamp((texel - edge) / width, -0.5, 0.5)) / size, layer);
  if (flat_) { dx = vec2(0.0); dy = vec2(0.0); }
${pages.map((_, i) => `  ${i < pages.length - 1 ? `if (page == ${i}u) ` : ''}return textureGrad(u_blocks${i}, at, dx, dy);`).join('\n')}
}
`;
  }

  /** Names the units `bind(first)` uses to a program that has {@link glsl}. */
  assign(program: WebGLProgram, first: number): void {
    const { gl } = this.device;
    gl.useProgram(program);
    this.arrays.forEach((_, i) => gl.uniform1i(gl.getUniformLocation(program, `u_blocks${i}`), first + i));
  }

  bind(first: number): void {
    const { gl } = this.device;
    this.arrays.forEach((a, i) => { gl.activeTexture(gl.TEXTURE0 + first + i); gl.bindTexture(gl.TEXTURE_2D_ARRAY, a); });
  }

  /** Bytes on the GPU. */
  get bytes(): number { return this.plan.pages.reduce((n, p) => n + p.layers * chainBytes(p.size), 0); }

  /** The pictures of a client tick. */
  tick(tick: number): void {
    if (tick === this.lastTick) return;
    this.lastTick = tick;
    for (const m of this.moving) if (this.draw(m, tick)) this.upload(m);
  }

  /** Puts the frames of a tick into the page's arrays; whether any is another one. */
  private draw(m: Moving, tick: number): boolean {
    const { pack } = this;
    let changed = false;
    m.textures.forEach((index, layer) => {
      const t = this.textures[index], { frame, next, mix } = frameAt(t, tick), was = layer * 3;
      if (m.shown[was] === frame && m.shown[was + 1] === next && m.shown[was + 2] === mix) return;
      m.shown[was] = frame; m.shown[was + 1] = next; m.shown[was + 2] = mix;
      changed = true;
      const chain = chainBytes(t.size);
      let a = t.at + frame * chain, b = t.at + next * chain;
      m.levels.forEach((out, level) => {
        const n = (t.size >> level) ** 2 * 4, to = layer * n;
        if (!mix) out.set(pack.subarray(a, a + n), to);
        else for (let i = 0; i < n; i++) out[to + i] = pack[a + i] + (pack[b + i] - pack[a + i]) * mix + 0.5;
        a += n; b += n;
      });
    });
    return changed;
  }

  private upload(m: Moving): void {
    const { gl } = this.device, { size } = this.plan.pages[m.page];
    gl.bindTexture(gl.TEXTURE_2D_ARRAY, this.arrays[m.page]);
    m.levels.forEach((pixels, level) => {
      gl.texSubImage3D(gl.TEXTURE_2D_ARRAY, level, 0, 0, 0, size >> level, size >> level, m.textures.length, gl.RGBA, gl.UNSIGNED_BYTE, pixels);
    });
  }

  restore(device: Device): void {
    this.device = device;
    const { gl } = device, { pages, shift, numbers } = this.plan, members: number[][] = pages.map(() => []);
    numbers.forEach((n, i) => { members[n >> shift][n & (1 << shift) - 1] = i; });
    // (another renderer may have left its own way of reading pixels)
    for (const p of [gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, gl.UNPACK_FLIP_Y_WEBGL]) gl.pixelStorei(p, false);
    for (const p of [gl.UNPACK_IMAGE_HEIGHT, gl.UNPACK_ROW_LENGTH]) gl.pixelStorei(p, 0);
    this.moving.length = 0;
    this.lastTick = NaN;
    gl.activeTexture(gl.TEXTURE0);
    this.arrays = pages.map(({ size, layers, animated }, page) => {
      const array = gl.createTexture()!, levels = Math.min(LEVELS, Math.log2(size) + 1);
      gl.bindTexture(gl.TEXTURE_2D_ARRAY, array);
      gl.texStorage3D(gl.TEXTURE_2D_ARRAY, levels, gl.RGBA8, size, size, layers);
      for (let level = 0, skip = 0; level < levels; level++) {
        const s = size >> level, n = s * s * 4, pixels = new Uint8Array(n * layers);
        members[page].forEach((t, layer) => pixels.set(this.pack.subarray(this.textures[t].at + skip, this.textures[t].at + skip + n), layer * n));
        gl.texSubImage3D(gl.TEXTURE_2D_ARRAY, level, 0, 0, 0, s, s, layers, gl.RGBA, gl.UNSIGNED_BYTE, pixels);
        skip += n;
      }
      gl.texParameteri(gl.TEXTURE_2D_ARRAY, gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_LINEAR);
      gl.texParameteri(gl.TEXTURE_2D_ARRAY, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
      for (const side of [gl.TEXTURE_WRAP_S, gl.TEXTURE_WRAP_T]) gl.texParameteri(gl.TEXTURE_2D_ARRAY, side, gl.CLAMP_TO_EDGE);
      if (animated) this.moving.push({
        page, textures: members[page].slice(0, animated), shown: new Float64Array(animated * 3).fill(-1),
        levels: Array.from({ length: levels }, (_, level) => new Uint8Array((size >> level) ** 2 * 4 * animated)),
      });
      return array;
    });
  }

  /** Whether the small pictures are used far away, or the full size everywhere. */
  mipmaps(on: boolean): void {
    const { gl } = this.device;
    gl.activeTexture(gl.TEXTURE0);
    for (const a of this.arrays) { gl.bindTexture(gl.TEXTURE_2D_ARRAY, a); gl.texParameteri(gl.TEXTURE_2D_ARRAY, gl.TEXTURE_MIN_FILTER, on ? gl.LINEAR_MIPMAP_LINEAR : gl.LINEAR); }
  }

  dispose(): void { for (const a of this.arrays) this.device.gl.deleteTexture(a); }
}
