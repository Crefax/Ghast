/// <reference lib="dom" />
/**
 * Draws many models with few calls. The vertices of every model lie in one buffer; the matrices of all parts in the
 * picture go to the GPU as one texture; every model with the same boxes, sheet and way of drawing is one instance of
 * the same call. An instance says where its matrices begin, which layer it is painted with, its light and colours.
 *
 * In a frame: `begin`, then per thing the style (light, tint, overlay), `model` and what lies over it, then `draw`.
 */
import type { Draw } from '../../shared/entity-data.js';
import { AIR_FRAGMENT, AIR_VERTEX } from '../air.js';
import type { Frame } from '../frame.js';
import { Upload, compile, uniforms, type Uniforms } from '../gl.js';
import { Lightmap } from '../lightmap.js';
import { M34, VERTEX, VertexWriter, type Mat34, type Rig } from './rig.js';
import { SHEETS, type Sheets, type Tex } from './sheets.js';

/** A run of vertices in the shared buffer. */
export interface Mesh { id: number; first: number; count: number }

/** Matrices side by side in a row of the texture (three texels each). */
const PER_ROW = 341, WIDTH = PER_ROW * 3;
/** Bytes and words of an instance. */
const STRIDE = 40, WORDS = STRIDE / 4;

/** `GLINT` is the number of a `Glint`, two bits; `SIDES`: shaded by the side as terrain is, not by the two lights; `SHAPE`: all of it in the overlay's colour. */
const FLAG = { FULL: 1, FLAT: 2, WRAP: 4, SOLID: 8, GLINT: 16, SIDES: 64, SHAPE: 128 } as const;
/** The enchantment's shimmer: none, as on armour, on items, on things that are models (shields). */
export const GLINT = { NONE: 0, ARMOUR: 1, ITEM: 2, MODEL: 3 } as const;

/**
 * How a pipeline differs: back sides hidden, blending (0 none, 1 mixed, 2 added). `through`: also behind other things;
 * `ghost`: hides nothing behind it; `loose`: blended, but in any order, since it lies on something solid, only adds light or is as faint as a name behind a wall.
 */
interface Way { cull: boolean; blend: 0 | 1 | 2; flags: number; through?: true; ghost?: true; loose?: true; /** Only hides what is behind it. */ mask?: true }
/**
 * Besides the data's own ways: `block`, shaded like terrain (falling sand); `text`, unshaded; `behind`, text seen
 * through walls; `shadow`, a stain on the ground; `beam` and `glow`, unshaded and fully lit, solid and see-through;
 * `mask`, which is not seen itself and keeps the water out of a boat.
 */
export type Look = Draw | 'block' | 'text' | 'behind' | 'shadow' | 'beam' | 'glow' | 'mask';
export const WAYS: Record<Look, Way> = {
  block: { cull: true, blend: 0, flags: FLAG.SIDES },
  text: { cull: false, blend: 1, flags: FLAG.FLAT, ghost: true },
  mask: { cull: false, blend: 0, flags: FLAG.FLAT, mask: true },
  behind: { cull: false, blend: 1, flags: FLAG.FLAT | FLAG.FULL, through: true, ghost: true, loose: true },
  shadow: { cull: false, blend: 1, flags: FLAG.FLAT | FLAG.FULL, ghost: true, loose: true },
  beam: { cull: false, blend: 0, flags: FLAG.FLAT | FLAG.FULL | FLAG.WRAP },
  glow: { cull: false, blend: 1, flags: FLAG.FLAT | FLAG.FULL | FLAG.WRAP, ghost: true },
  solid: { cull: true, blend: 0, flags: FLAG.SOLID },
  cutout: { cull: false, blend: 0, flags: 0 },
  cutout_cull: { cull: true, blend: 0, flags: 0 },
  translucent: { cull: false, blend: 1, flags: 0 },
  translucent_cull: { cull: true, blend: 1, flags: 0 },
  emissive: { cull: false, blend: 1, flags: FLAG.FULL, loose: true },
  eyes: { cull: true, blend: 1, flags: FLAG.FULL | FLAG.FLAT, loose: true },
  swirl: { cull: false, blend: 2, flags: FLAG.FULL | FLAG.FLAT | FLAG.WRAP, loose: true },
};

/** The same for pictures whose texels are there or not: only what adds to the light behind it has to be blended. */
const PLAIN = Object.fromEntries(Object.entries(WAYS).map(([k, w]) => [k, w.blend === 1 && !w.ghost ? { ...w, blend: 0, loose: undefined } : w])) as Record<Look, Way>;

/** What is drawn of a shape alone: nothing that has no body. */
const BODILESS: ReadonlySet<Look> = new Set(['text', 'behind', 'shadow', 'beam', 'glow', 'mask', 'swirl']);
const SHAPES = { culled: { cull: true, blend: 0, flags: FLAG.SHAPE }, open: { cull: false, blend: 0, flags: FLAG.SHAPE } } as const satisfies Record<string, Way>;

const VS = `#version 300 es
precision highp float;
precision highp int;
precision highp sampler2D;
layout(location=0) in vec3 a_pos;
layout(location=1) in vec2 a_uv;
layout(location=2) in ivec4 a_side; // normal in 1/127, part
layout(location=3) in uint a_layer;
layout(location=4) in uvec2 i_place; // first matrix, layer | flags << 16
layout(location=5) in vec4 i_tint;
layout(location=6) in vec4 i_overlay;
layout(location=7) in vec4 i_light; // block, sky
layout(location=8) in vec2 i_shift;
layout(location=9) in vec2 i_size;
layout(location=10) in vec2 i_stretch;
uniform mat4 u_viewProj;
uniform sampler2D u_parts;
uniform vec3 u_light0;
uniform vec3 u_light1;
centroid out vec2 v_uv; // (with antialiasing a pixel's middle may lie outside the side, and show the texel beside it)
out vec4 v_front;
out vec4 v_back;
out vec3 v_lightmap;
out vec2 v_air;
out vec4 v_overlay; // (this and the next two are the same at all corners, but not flat: gl.ts, compile)
out vec2 v_layer; // layer, flags
out vec2 v_size;
${Lightmap.GLSL}${AIR_VERTEX}
// the back of a face: lit as such from 26.x on, before it as its front is
uniform float u_back;
float shade(vec3 n) { return min(1.0, 0.4 + 0.6 * (max(0.0, dot(n, u_light0)) + max(0.0, dot(n, u_light1)))); }
float sideShade(vec3 n) { vec3 s = n * n; return s.x * 0.6 + s.y * (n.y > 0.0 ? 1.0 : 0.5) + s.z * 0.8; }
void main() {
  int m = int(i_place.x) + (a_side.w & 255);
  vec3 side = vec3(a_side.xyz) / 127.0;
  ivec2 at = ivec2(m % ${PER_ROW} * 3, m / ${PER_ROW});
  vec4 r0 = texelFetch(u_parts, at, 0), r1 = texelFetch(u_parts, at + ivec2(1, 0), 0), r2 = texelFetch(u_parts, at + ivec2(2, 0), 0);
  vec4 p = vec4(a_pos, 1.0);
  vec3 pos = vec3(dot(r0, p), dot(r1, p), dot(r2, p));
  gl_Position = u_viewProj * vec4(pos, 1.0);
  uint flags = i_place.y >> 16;
  v_uv = a_uv * i_stretch + i_shift;
  v_layer = vec2(float((i_place.y & 0xffffu) + a_layer), float(flags));
  v_size = i_size;
  vec3 n = vec3(dot(r0.xyz, side), dot(r1.xyz, side), dot(r2.xyz, side));
  n /= max(length(n), 1e-9);
  bool flat_ = (flags & ${FLAG.FLAT}u) != 0u, sides = (flags & ${FLAG.SIDES}u) != 0u;
  v_front = vec4(i_tint.rgb * (flat_ ? 1.0 : sides ? sideShade(n) : shade(n)), i_tint.a);
  v_back = vec4(i_tint.rgb * (flat_ ? 1.0 : sides ? sideShade(-n) : shade(n * u_back)), i_tint.a);
  v_lightmap = (flags & ${FLAG.FULL}u) != 0u ? vec3(1.0) : lightColor(i_light.xy);
  v_overlay = i_overlay;
  v_air = airDistance(pos);
}`;

/** `texel` is the sheet's or the block textures' way to a colour. */
const fragment = (texel: string): string => `#version 300 es
precision highp float;
precision highp int;
precision highp sampler2DArray;
centroid in vec2 v_uv;
in vec4 v_front;
in vec4 v_back;
in vec3 v_lightmap;
in vec2 v_air;
in vec4 v_overlay;
in vec2 v_layer;
in vec2 v_size;
uniform sampler2D u_glint;
uniform sampler2D u_glintArmour;
// the way of the picture over the thing; before 1.15 two of them, and in colour
uniform mat3 u_glintAt;
uniform mat3 u_glintAt2;
uniform vec4 u_glintTint;
out vec4 o;
${texel}${AIR_FRAGMENT}
void main() {
  uint flags = uint(v_layer.y + 0.5);
  vec4 t = texel(uint(v_layer.x + 0.5), (flags & ${FLAG.WRAP}u) != 0u ? fract(v_uv) : v_uv, v_size);
  if ((flags & ${FLAG.SOLID}u) != 0u) t.a = 1.0;
  if (t.a < 0.1) discard;
  if ((flags & ${FLAG.SHAPE}u) != 0u) { o = vec4(v_overlay.rgb, 1.0); return; }
  t *= gl_FrontFacing ? v_front : v_back;
  vec3 c = mix(t.rgb, v_overlay.rgb, v_overlay.a) * v_lightmap;
  uint kind = (flags >> 4) & 3u;
  if (kind != 0u) {
    // (items lie in an atlas for the game, a picture of 16 texels is a small part of it)
    vec3 p = vec3(v_uv * (kind == 1u ? 0.16 : kind == 2u ? 0.125 : 0.5), 1.0);
    vec2 a = (u_glintAt * p).xy, b = (u_glintAt2 * p).xy;
    vec3 g = (kind == 1u ? texture(u_glintArmour, a).rgb : texture(u_glint, a).rgb) * u_glintTint.rgb;
    c += g * g;
    if (u_glintTint.a > 0.0) { g = texture(u_glint, b).rgb * u_glintTint.rgb; c += g * g; }
  }
#ifdef ADDED
  o = vec4(c * (1.0 - airAmount(v_air)), t.a);
#else
  o = vec4(inAir(c, v_air), t.a);
#endif
}`;

const SHEET_TEXEL = `
uniform sampler2DArray u_sheet;
vec4 texel(uint layer, vec2 uv, vec2 size) { return texture(u_sheet, vec3(uv * size, float(layer))); }
`;

/** The numbers of the sheets that stand for the block textures and those only items have. */
export const BLOCK_SHEET = SHEETS, ITEM_SHEET = SHEETS + 1;
/** What the batch needs of render/blocktextures.ts to draw blocks and items. */
export interface BlockSheet { readonly glsl: string; readonly units: number; assign(program: WebGLProgram, first: number): void; bind(first: number): void }

/** (the lightmap has a unit for all, gl.ts) */
const UNIT = { parts: 0, glint: 1, armour: 2, sheet: 3 } as const;

/** One call: instances of one mesh drawn in one way. */
interface Bucket { mesh: Mesh; sheet: number; way: Way; order: number; n: number; words: Uint32Array<ArrayBuffer> }
/** One blended thing: they are drawn from far to near. */
interface Blended { mesh: Mesh; sheet: number; way: Way; far: number; seq: number; word: number }

/** The size of (1, 1, 1): what `tint` is when nothing is tinted. */
export const WHITE = 0xffffffff;
/** 0xRRGGBB and an alpha to the bytes the instances hold. */
export const rgba = (rgb: number, a = 1): number => ((Math.round(a * 255) << 24) | ((rgb & 255) << 16) | (rgb & 0xff00) | ((rgb >> 16) & 255)) >>> 0;

export class Batch {
  // ---- how the next models look
  /** Block and sky light, 0..15. */
  block = 0; sky = 15;
  /** `rgba()`: multiplied with the texture. */
  tint = WHITE;
  /** `rgba()`: mixed in before the light, its alpha is its share. */
  overlay = 0;
  /** One of {@link GLINT}. */
  glint = 0;
  /** Way of the texture over the model, in whole textures, and how often it is repeated across and downwards. */
  shiftU = 0; shiftV = 0; stretchU = 1; stretch = 1;
  /** Blended things are sorted by this: the square of the distance of what they belong to. */
  far = 0;

  /** The matrices of this frame's parts. */
  matrices: Mat34 = new Float32Array(M34 * PER_ROW * 4);
  private parts = 0;
  private readonly buckets = new Map<number, Bucket>();
  private readonly used: Bucket[] = [];
  private readonly blended: Blended[] = [];
  private blendedCount = 0;
  private blendedWords = new Uint32Array(WORDS * 64);
  private readonly one = new Uint32Array(WORDS);
  private readonly oneF = new Float32Array(this.one.buffer);
  private staging: Uint32Array<ArrayBuffer> = new Uint32Array(WORDS * 256);

  private readonly programs = new Map<number, { program: WebGLProgram; u: Uniforms }>();
  private vao: WebGLVertexArrayObject | null = null;
  private vertices: WebGLBuffer | null = null;
  private vertexBytes = 0; private vertexUsed = 0;
  private instances: WebGLBuffer | null = null;
  private partTexture: WebGLTexture | null = null;
  private partRows = 0;
  private meshes = 0;
  private glints: [item: WebGLTexture | null, armour: WebGLTexture | null] = [null, null];
  /** The glint of the version: before 1.15 two pictures wander over each other; it was faster once. */
  era = 26;
  /** Not 0: everything is only its shape, in this colour (as `overlay`). */
  shape = 0;
  /** Calls and instances of the last frame. */
  readonly stats = { draws: 0, instances: 0, parts: 0 };
  /** Vanilla's two lights; the Nether's second one shines from below. */
  readonly light0: [number, number, number] = [0.16169, 0.80845, -0.56592];
  readonly light1: [number, number, number] = [-0.16169, 0.80845, 0.56592];

  private readonly upload: Upload;

  constructor(private gl: WebGL2RenderingContext, readonly sheets: Sheets, private readonly blocks: BlockSheet | null = null) {
    this.upload = new Upload(gl);
    this.glints = [dark(gl), dark(gl)];
    this.vao = gl.createVertexArray();
    this.instances = gl.createBuffer();
    this.partTexture = gl.createTexture();
    this.reserve(VERTEX * 4096);
  }

  // ---- geometry

  /** Puts vertices into the shared buffer. */
  mesh(w: VertexWriter): Mesh {
    const { gl } = this, data = w.data(), at = this.vertexUsed;
    this.reserve(at + data.length);
    this.upload.write(gl.ARRAY_BUFFER, this.vertices, at, data);
    this.vertexUsed += data.length;
    return { id: this.meshes++, first: at / VERTEX, count: w.count };
  }

  private reserve(bytes: number): void {
    if (bytes <= this.vertexBytes) return;
    const { gl } = this, next = gl.createBuffer(), size = Math.max(bytes, this.vertexBytes * 2);
    gl.bindBuffer(gl.COPY_WRITE_BUFFER, next);
    gl.bufferData(gl.COPY_WRITE_BUFFER, size, gl.STATIC_DRAW);
    if (this.vertices) {
      gl.bindBuffer(gl.COPY_READ_BUFFER, this.vertices);
      gl.copyBufferSubData(gl.COPY_READ_BUFFER, gl.COPY_WRITE_BUFFER, 0, 0, this.vertexUsed);
      gl.deleteBuffer(this.vertices);
    }
    this.vertices = next; this.vertexBytes = size;
    gl.bindVertexArray(this.vao);
    gl.bindBuffer(gl.ARRAY_BUFFER, next);
    for (let i = 0; i < 4; i++) gl.enableVertexAttribArray(i);
    gl.vertexAttribPointer(0, 3, gl.FLOAT, false, VERTEX, 0);
    gl.vertexAttribPointer(1, 2, gl.FLOAT, false, VERTEX, 12);
    gl.vertexAttribIPointer(2, 4, gl.BYTE, VERTEX, 20);
    gl.vertexAttribIPointer(3, 1, gl.UNSIGNED_SHORT, VERTEX, 24);
    for (let i = 4; i < 11; i++) { gl.enableVertexAttribArray(i); gl.vertexAttribDivisor(i, 1); }
    gl.bindVertexArray(null);
  }

  // ---- a frame

  /** `first`: of this picture; others can follow, each with its own `draw` (names over everything, the hand). */
  begin(first = true): void {
    if (first) this.stats.draws = this.stats.instances = this.stats.parts = 0;
    this.parts = 0;
    this.blendedCount = 0;
    for (const b of this.used) b.n = 0;
    this.used.length = 0;
    this.block = 0; this.sky = 15; this.far = 0;
    this.plain();
  }

  /** No tint, no overlay, no glint; the light stays. */
  plain(): void { this.tint = WHITE; this.overlay = 0; this.glint = 0; this.shiftU = this.shiftV = 0; this.stretchU = this.stretch = 1; }

  /** One matrix, for a mesh without parts; its number. */
  at(m: Mat34): number {
    const at = this.room(1);
    this.matrices.set(m, at * M34);
    return at;
  }

  /** Room for the matrices of `n` parts; the number of the first. */
  room(n: number): number {
    const at = this.parts;
    this.parts += n;
    if (this.parts * M34 > this.matrices.length) {
      const old = this.matrices;
      this.matrices = new Float32Array(Math.max(this.parts * M34, old.length * 2));
      this.matrices.set(old);
    }
    return at;
  }

  /** The matrices of a posed rig; returns the number of the first, for `put` and `matrixOf`. */
  pose(rig: Rig, world: Mat34): number {
    const at = this.room(rig.joints.length);
    rig.matrices(world, this.matrices, at * M34);
    return at;
  }

  /** The matrix of a part, as a view that later `pose`s may leave behind: use it at once. */
  matrixOf(base: number, part: number): Mat34 { return this.matrices.subarray((base + part) * M34, (base + part + 1) * M34); }

  /**
   * Draws a mesh with the matrices from `base` on in the present style. `order`, 0..15: what lies exactly on another
   * mesh has a higher one and is drawn after it (eyes, collars).
   */
  put(mesh: Mesh, base: number, tex: Tex, draw: Look, order = 0): void {
    tex.used = this.sheets.frame;
    if (!tex.ready || !mesh.count || this.shape && BODILESS.has(draw)) return;
    // blending costs a sort and calls of its own: a picture without half see-through pixels, not faded, needs none
    const way = this.shape ? SHAPES[WAYS[draw].cull ? 'culled' : 'open'] : (!tex.blended && this.tint >>> 24 === 255 ? PLAIN : WAYS)[draw];
    this.instance(base, tex.layer, way.flags, tex.u, tex.v);
    this.add(mesh, tex.sheet, way, order);
  }

  /** The same for a mesh whose vertices name block or item textures: `sheet` is BLOCK_SHEET or ITEM_SHEET. */
  putBlocks(mesh: Mesh, base: number, sheet: number, draw: Look, order = 0): void {
    if (!(sheet === ITEM_SHEET ? this.items : this.blocks) || !mesh.count || this.shape && BODILESS.has(draw)) return;
    const way = this.shape ? SHAPES.open : WAYS[draw];
    this.instance(base, 0, way.flags, 1, 1);
    this.add(mesh, sheet, way, order);
  }
  /** The textures only items have, once they are loaded. */
  items: BlockSheet | null = null;

  private instance(base: number, layer: number, flags: number, u: number, v: number): void {
    const { one } = this;
    // a texture that wanders comes in again on the other side
    one[0] = base; one[1] = layer | (flags | this.glint * FLAG.GLINT | (this.shiftU || this.shiftV || this.stretch > 1 ? FLAG.WRAP : 0)) << 16;
    one[2] = this.tint; one[3] = this.shape || this.overlay;
    one[4] = Math.round(this.block * 17) | Math.round(this.sky * 17) << 8;
    this.oneF[5] = this.shiftU; this.oneF[6] = this.shiftV;
    one[7] = Math.round(u * 65535) | Math.round(v * 65535) << 16;
    this.oneF[8] = this.stretchU; this.oneF[9] = this.stretch;
  }

  private add(mesh: Mesh, sheet: number, way: Way, order: number): void {
    if (way.blend && !way.loose) {
      const i = this.blendedCount++;
      const b = this.blended[i] ??= { mesh, sheet, way, far: 0, seq: 0, word: 0 };
      b.mesh = mesh; b.sheet = sheet; b.way = way; b.far = this.far; b.seq = i; b.word = i * WORDS;
      if ((i + 1) * WORDS > this.blendedWords.length) this.blendedWords = grown(this.blendedWords);
      this.blendedWords.set(this.one, i * WORDS);
      return;
    }
    // (what differs only in its flags goes together)
    const key = ((mesh.id * 8 + sheet) * 64 + (way.cull ? 1 : 0) + (way.mask ? 2 : 0) + way.blend * 4 + (way.ghost ? 16 : 0) + (way.through ? 32 : 0)) * 16 + order;
    let b = this.buckets.get(key);
    if (!b) this.buckets.set(key, b = { mesh, sheet, way, order, n: 0, words: new Uint32Array(WORDS * 4) });
    if (!b.n) this.used.push(b);
    if ((b.n + 1) * WORDS > b.words.length) b.words = grown(b.words);
    const { words } = b, { one } = this;
    for (let i = 0, o = b.n++ * WORDS; i < WORDS; i++) words[o + i] = one[i];
  }

  /** The pictures of the enchantment glint, for items and for armour. */
  setGlint(item: ImageBitmap, armour: ImageBitmap): void {
    const { gl } = this;
    [item, armour].forEach((img, i) => {
      gl.activeTexture(gl.TEXTURE0);
      gl.bindTexture(gl.TEXTURE_2D, this.glints[i]);
      for (const p of [gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, gl.UNPACK_FLIP_Y_WEBGL]) gl.pixelStorei(p, false);
      for (const p of [gl.UNPACK_IMAGE_HEIGHT, gl.UNPACK_ROW_LENGTH]) gl.pixelStorei(p, 0);
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, img);
    });
  }

  /** Everything put since `begin`: solid things first, then the blended ones from far to near. */
  draw(f: Pick<Frame, 'viewProj' | 'now'>): void {
    const { gl, used, blended, blendedCount, stats } = this;
    stats.parts += this.parts;
    if (!used.length && !blendedCount) return;
    // one buffer for all instances, in the order they are drawn
    used.sort((a, b) => a.way.blend - b.way.blend || a.order - b.order || a.sheet - b.sheet || Number(a.way.cull) - Number(b.way.cull) || a.mesh.id - b.mesh.id);
    let total = blendedCount;
    for (const b of used) total += b.n;
    if (total * WORDS > this.staging.length) this.staging = new Uint32Array(total * WORDS * 2);
    const { staging } = this;
    let at = 0;
    for (const b of used) { staging.set(b.words.subarray(0, b.n * WORDS), at * WORDS); at += b.n; }
    const sorted = blended.slice(0, blendedCount).sort((a, b) => b.far - a.far || a.seq - b.seq), solid = at;
    for (const b of sorted) { staging.set(this.blendedWords.subarray(b.word, b.word + WORDS), at * WORDS); at++; }

    this.uploadParts();
    gl.bindVertexArray(this.vao);
    gl.bindBuffer(gl.ARRAY_BUFFER, this.instances);
    gl.bufferData(gl.ARRAY_BUFFER, staging.subarray(0, total * WORDS), gl.STREAM_DRAW);
    gl.depthFunc(gl.LEQUAL);
    at = 0;
    let blends = false;
    for (const b of used) {
      if (b.way.blend && !blends) { blends = true; gl.enable(gl.BLEND); }
      this.run(f, b.mesh, b.sheet, b.way, at, b.n); at += b.n;
    }
    if (blendedCount) {
      if (!blends) gl.enable(gl.BLEND);
      blends = true;
      for (let i = 0; i < sorted.length;) {
        const b = sorted[i];
        let n = 1;
        while (i + n < sorted.length && sorted[i + n].mesh === b.mesh && sorted[i + n].sheet === b.sheet && sorted[i + n].way === b.way) n++;
        this.run(f, b.mesh, b.sheet, b.way, solid + i, n);
        i += n;
      }
    }
    if (blends) gl.disable(gl.BLEND);
    gl.depthFunc(gl.LEQUAL);
    gl.depthMask(true);
    gl.colorMask(true, true, true, true);
    gl.disable(gl.CULL_FACE);
    gl.bindVertexArray(null);
    this.current = null;
  }

  private current: WebGLProgram | null = null;

  private run(f: Pick<Frame, 'viewProj' | 'now'>, mesh: Mesh, sheet: number, way: Way, first: number, n: number): void {
    const { gl } = this, blocks = sheet === BLOCK_SHEET ? this.blocks : sheet === ITEM_SHEET ? this.items : null, added = way.blend === 2;
    const p = this.program(sheet, blocks, added);
    if (this.current !== p.program) { this.current = p.program; this.use(p, f, blocks); }
    if (!blocks) this.sheets.bind(UNIT.sheet, sheet);
    if (way.cull) gl.enable(gl.CULL_FACE); else gl.disable(gl.CULL_FACE);
    gl.depthFunc(way.through ? gl.ALWAYS : gl.LEQUAL);
    gl.depthMask(!way.ghost);
    gl.colorMask(!way.mask, !way.mask, !way.mask, !way.mask);
    if (way.blend) { if (added) gl.blendFunc(gl.ONE, gl.ONE); else gl.blendFuncSeparate(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA, gl.ONE, gl.ONE_MINUS_SRC_ALPHA); }
    const o = first * STRIDE;
    gl.vertexAttribIPointer(4, 2, gl.UNSIGNED_INT, STRIDE, o);
    gl.vertexAttribPointer(5, 4, gl.UNSIGNED_BYTE, true, STRIDE, o + 8);
    gl.vertexAttribPointer(6, 4, gl.UNSIGNED_BYTE, true, STRIDE, o + 12);
    gl.vertexAttribPointer(7, 4, gl.UNSIGNED_BYTE, true, STRIDE, o + 16);
    gl.vertexAttribPointer(8, 2, gl.FLOAT, false, STRIDE, o + 20);
    gl.vertexAttribPointer(9, 2, gl.UNSIGNED_SHORT, true, STRIDE, o + 28);
    gl.vertexAttribPointer(10, 2, gl.FLOAT, false, STRIDE, o + 32);
    gl.drawArraysInstanced(gl.TRIANGLES, mesh.first, mesh.count, n);
    this.stats.draws++; this.stats.instances += n;
  }

  private program(sheet: number, blocks: BlockSheet | null, added: boolean): { program: WebGLProgram; u: Uniforms } {
    const key = (blocks ? sheet * 2 : 0) + (added ? 1 : 0);
    let p = this.programs.get(key);
    if (!p) {
      const { gl } = this;
      const texel = blocks ? `${blocks.glsl}\nvec4 texel(uint n, vec2 uv, vec2 size) { return blockTexel(n, uv, false); }\n` : SHEET_TEXEL;
      const fs = fragment(texel), program = compile(gl, VS, added ? fs.replace('\n', '\n#define ADDED\n') : fs);
      p = { program, u: uniforms(gl, program, ['u_viewProj', 'u_parts', 'u_light0', 'u_light1', 'u_back', 'u_glint', 'u_glintArmour', 'u_glintAt', 'u_glintAt2', 'u_glintTint', 'u_sheet']) };
      gl.useProgram(program);
      gl.uniform1i(p.u.u_parts, UNIT.parts); gl.uniform1i(p.u.u_glint, UNIT.glint); gl.uniform1i(p.u.u_glintArmour, UNIT.armour);
      if (blocks) blocks.assign(program, UNIT.sheet); else gl.uniform1i(p.u.u_sheet, UNIT.sheet);
      this.programs.set(key, p);
    }
    return p;
  }

  private use({ program, u }: { program: WebGLProgram; u: Uniforms }, f: Pick<Frame, 'viewProj' | 'now'>, blocks: BlockSheet | null): void {
    const { gl, light0, light1 } = this;
    gl.useProgram(program);
    gl.uniformMatrix4fv(u.u_viewProj, false, f.viewProj);
    gl.uniform3f(u.u_light0, light0[0], light0[1], light0[2]);
    gl.uniform3f(u.u_light1, light1[0], light1[1], light1[2]);
    gl.uniform1f(u.u_back, this.era >= 21 ? -1 : 1);
    const { now } = f, old = this.era < 15, t = now * (this.era < 20 ? 8 : 4), { glintM } = this;
    if (old) {
      gl.uniformMatrix3fv(u.u_glintAt, false, glintMatrix((now % 3000) / 3000, 0, -50, glintM));
      gl.uniformMatrix3fv(u.u_glintAt2, false, glintMatrix(-(now % 4873) / 4873, 0, 10, glintM));
      gl.uniform4f(u.u_glintTint, 0.5, 0.25, 0.8, 1);
    } else {
      gl.uniformMatrix3fv(u.u_glintAt, false, glintMatrix(-(t % 110000) / 110000, (t % 30000) / 30000, 10, glintM));
      gl.uniform4f(u.u_glintTint, 0.75, 0.75, 0.75, 0);
    }
    this.glints.forEach((g, i) => { gl.activeTexture(gl.TEXTURE0 + UNIT.glint + i); gl.bindTexture(gl.TEXTURE_2D, g); });
    gl.activeTexture(gl.TEXTURE0 + UNIT.parts);
    gl.bindTexture(gl.TEXTURE_2D, this.partTexture);
    blocks?.bind(UNIT.sheet);
  }
  private readonly glintM = new Float32Array(9);

  private uploadParts(): void {
    const { gl } = this, rows = Math.max(1, Math.ceil(this.parts / PER_ROW));
    gl.activeTexture(gl.TEXTURE0 + UNIT.parts);
    gl.bindTexture(gl.TEXTURE_2D, this.partTexture);
    for (const p of [gl.UNPACK_ROW_LENGTH, gl.UNPACK_IMAGE_HEIGHT]) gl.pixelStorei(p, 0);
    if (rows > this.partRows) {
      this.partRows = Math.max(rows, this.partRows * 2);
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA32F, WIDTH, this.partRows, 0, gl.RGBA, gl.FLOAT, null);
      for (const q of [gl.TEXTURE_MIN_FILTER, gl.TEXTURE_MAG_FILTER]) gl.texParameteri(gl.TEXTURE_2D, q, gl.NEAREST);
      for (const q of [gl.TEXTURE_WRAP_S, gl.TEXTURE_WRAP_T]) gl.texParameteri(gl.TEXTURE_2D, q, gl.CLAMP_TO_EDGE);
    }
    const n = rows * PER_ROW * M34;
    if (this.matrices.length < n) { const old = this.matrices; this.matrices = new Float32Array(n); this.matrices.set(old); }
    gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, WIDTH, rows, gl.RGBA, gl.FLOAT, this.matrices.subarray(0, n));
  }

  dispose(): void {
    const { gl } = this;
    for (const p of this.programs.values()) gl.deleteProgram(p.program);
    this.programs.clear();
    this.upload.dispose(); gl.deleteBuffer(this.vertices); gl.deleteBuffer(this.instances); gl.deleteVertexArray(this.vao);
    for (const t of [this.partTexture, ...this.glints]) gl.deleteTexture(t);
  }
}

function grown(a: Uint32Array<ArrayBuffer>): Uint32Array<ArrayBuffer> { const b = new Uint32Array(a.length * 2); b.set(a); return b; }

/** How the glint lies on a thing: shifted, and tilted by some degrees. */
function glintMatrix(x: number, y: number, tilt: number, out: Float32Array): Float32Array {
  const c = Math.cos(tilt * Math.PI / 180), s = Math.sin(tilt * Math.PI / 180);
  out[0] = c; out[1] = s; out[2] = 0;
  out[3] = -s; out[4] = c; out[5] = 0;
  out[6] = x; out[7] = y; out[8] = 1;
  return out;
}

/** A texture that shows nothing until its picture is there: filtered and repeated. */
function dark(gl: WebGL2RenderingContext): WebGLTexture | null {
  const t = gl.createTexture();
  gl.activeTexture(gl.TEXTURE0);
  gl.bindTexture(gl.TEXTURE_2D, t);
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array(4));
  for (const f of [gl.TEXTURE_MIN_FILTER, gl.TEXTURE_MAG_FILTER]) gl.texParameteri(gl.TEXTURE_2D, f, gl.LINEAR);
  return t;
}
