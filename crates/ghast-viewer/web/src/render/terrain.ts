/// <reference lib="dom" />
/**
 * The blocks of the world: takes the worker's meshes into the arenas (arena.ts), asks what can be seen (visibility.ts)
 * and draws it region by region in three passes: solid and cut-out quads near to far, blended ones far to near.
 */
import { QUAD_BYTES, VERTEX_GLSL } from '../world/vertex.js';
import { HEAD, Head } from '../world/schedule.js';
import { Arena, type DrawList, type Mesh, type Region } from './arena.js';
import type { BlockTextures } from './blocktextures.js';
import type { Device } from './device.js';
import type { Frame, Renderer } from './frame.js';
import { AIR_FRAGMENT, AIR_OVER_SKY, AIR_VERTEX } from './air.js';
import { compile, uniforms, type Uniforms } from './gl.js';
import { Lightmap } from './lightmap.js';
import type { Visibility, Want } from './visibility.js';

const VS = `#version 300 es
precision highp float;
precision highp int;
layout(location=0) in uvec4 a_vertex;
uniform mat4 u_viewProj;
uniform vec3 u_region;
uniform vec3 u_eye;
out float v_texture; // (the same at all corners, but not flat: gl.ts, compile)
out float v_flat;
out vec2 v_uv;
out vec3 v_color;
out vec2 v_air;
${VERTEX_GLSL}${Lightmap.GLSL}${AIR_VERTEX}
void main() {
  // whole blocks first and the camera's fraction last: a corner two regions share is the same point for both
  vec3 p = (terrainPosition(a_vertex) + terrainSection(a_vertex) + u_region) - u_eye;
  gl_Position = u_viewProj * vec4(p, 1.0);
  v_texture = float(terrainTexture(a_vertex));
  v_flat = terrainNoMips(a_vertex) ? 1.0 : 0.0;
  v_uv = terrainUv(a_vertex);
  v_color = terrainColor(a_vertex) * lightColor(terrainLight(a_vertex));
  v_air = airDistance(p);
}`;

const fragment = (pass: Pass, textures: BlockTextures): string => `#version 300 es
precision highp float;
precision highp int;
in float v_texture;
in float v_flat;
in vec2 v_uv;
in vec3 v_color;
in vec2 v_air;
out vec4 o_color;
${textures.glsl}${AIR_FRAGMENT}${AIR_OVER_SKY}
void main() {
  vec4 t = blockTexel(uint(v_texture + 0.5), v_uv, v_flat > 0.5);
  ${pass === 'cutout' ? 'if (t.a < 0.5) discard;' : ''}
  o_color = vec4(inAirOverSky(t.rgb * v_color, v_air), ${pass === 'blended' ? 't.a' : '1.0'});
}`;

type Pass = 'solid' | 'cutout' | 'blended';
const PASSES: readonly Pass[] = ['solid', 'cutout', 'blended'];
interface Program { program: WebGLProgram; u: Uniforms }

/** Where the camera is, as far as the terrain needs to know (the worker's box around it answers). */
export interface Surroundings { opaqueAt(x: number, y: number, z: number): boolean }

/** A batch of the worker (world/messages.ts, `meshes`). */
export interface MeshBatch { words: ArrayBuffer; heads: Int32Array; count: number }
type Waiting = MeshBatch | { orders: Int32Array } | { drop: [cx: number, cz: number] };

/** Bytes of meshes that go to the GPU in one frame, unless a single batch has more: a batch is never split, so the sections of an edit change together. */
const UPLOAD_BYTES = 3 << 20;
/** The spare room of the arenas is given back when nothing has come for this long, ms. */
const QUIET_MS = 1000;
/**
 * More bytes of quads than this are not kept for later: of the meshes no line from the camera has reached for a while, those
 * go first that could be seen the longest time ago. What can be seen now always stays, however much it is.
 */
const KEEP_BYTES = 48 << 20, KEEP_MS = 10_000;
/** How often that is looked at, ms. */
const SWEEP_MS = 1000;

/** Texture units: the lightmap, then the pages of the block textures. */
const LIGHT_UNIT = 0, BLOCK_UNIT = 1;

export interface TerrainOptions {
  /** Passes left out for debugging. */
  skip?: ReadonlySet<string>;
  /** The buffer of a batch that is on the GPU now: the worker takes it again. */
  recycle(words: ArrayBuffer): void;
  /** What the worker is to mesh has changed. */
  want(want: Want): void;
  /** These sections (cx, sy, cz in turn) have no mesh any more; when they are wanted again, they need a new one. */
  forget(list: Int32Array): void;
  /** Bytes of quads to keep, instead of {@link KEEP_BYTES}. */
  keep?: number;
  /** After a lost context: every mesh is needed again. */
  again(): void;
}

export class Terrain implements Renderer {
  private arena: Arena;
  private programs: Record<Pass, Program>;
  private readonly waiting: Waiting[] = [];
  /** Regions with something in the picture, nearest first. */
  private readonly regions: Region[] = [];
  private frame = 0;
  private minY = 0;
  private rows = 0;
  /** Of the last picture: draw calls, quads and sections. */
  drawn = 0;
  quads = 0;
  sections = 0;
  /** performance.now() of the last upload (the adaptive resolution waits for loading to settle). */
  uploadsAt = 0;
  private sweptAt = 0;
  /** Sections whose meshes were let go and have not come again. */
  private readonly gone = new Set<string>();
  /** Bytes since the last frame began. */
  private uploaded = 0;

  constructor(private device: Device, private textures: BlockTextures, readonly lightmap: Lightmap, readonly visibility: Visibility,
    private readonly around: Surroundings, private readonly options: TerrainOptions) {
    this.arena = new Arena(device.gl);
    this.programs = this.compile();
  }

  private compile(): Record<Pass, Program> {
    const { gl } = this.device, out = {} as Record<Pass, Program>;
    for (const pass of PASSES) {
      const program = compile(gl, VS, fragment(pass, this.textures));
      out[pass] = { program, u: uniforms(gl, program, ['u_viewProj', 'u_region', 'u_eye', 'u_lightmap']) };
      this.textures.assign(program, BLOCK_UNIT);
      gl.uniform1i(out[pass].u.u_lightmap, LIGHT_UNIT);
    }
    return out;
  }

  /** Sections with something to draw. */
  get count(): number { return this.arena.count; }
  get gpuBytes(): number { return this.arena.bytes; }

  // ---- the worker's messages

  /** Another world: its bottom and its height in sections. */
  configure(minY: number, rows: number): void { this.minY = minY; this.rows = rows; this.visibility.configure(minY, rows); this.clear(); }

  /** (At once, while the frame has room for it: the worker waits for its buffers, and frames may be slow.) */
  meshes(batch: MeshBatch): void { this.waiting.push(batch); this.take(performance.now()); }
  orders(list: Int32Array): void { this.waiting.push({ orders: list }); }
  /** (At once too: without frames, columns go for as long as the bot walks. Once more behind a batch that waits and has a mesh of it.) */
  drop(cx: number, cz: number): void {
    this.arena.drop(cx, cz);
    for (let sy = 0; this.gone.size && sy < this.rows; sy++) this.gone.delete(`${cx},${sy},${cz}`);
    if (this.waiting.some(w => 'words' in w && holds(w, cx, cz))) this.waiting.push({ drop: [cx, cz] });
    this.visibility.drop(cx, cz);
  }

  /** The world is gone. */
  clear(): void {
    for (const w of this.waiting) if ('words' in w) this.options.recycle(w.words);
    this.waiting.length = 0;
    this.gone.clear();
    this.arena.clear();
    this.visibility.clear();
  }

  /** What waits for the GPU, in the order it came, up to {@link UPLOAD_BYTES} from one frame to the next. */
  private take(now: number): void {
    const { arena, waiting } = this;
    this.device.gl.bindVertexArray(null);
    let done = 0;
    for (; done < waiting.length; done++) {
      const w = waiting[done];
      if ('drop' in w) { arena.drop(...w.drop); continue; }
      if ('orders' in w) { this.reorder(w.orders); continue; }
      const size = this.sizeOf(w);
      if (this.uploaded && this.uploaded + size > UPLOAD_BYTES) break;
      this.uploaded += size;
      this.upload(w);
      this.uploadsAt = now;
    }
    waiting.splice(0, done);
  }

  private sizeOf({ heads, count }: MeshBatch): number {
    let quads = 0;
    for (let i = 0; i < count; i++) quads += heads[i * HEAD + Head.solid] + heads[i * HEAD + Head.cutout] + heads[i * HEAD + Head.blended];
    return quads * 64;
  }

  private upload({ words, heads, count }: MeshBatch): void {
    const from = new Uint32Array(words), unseen: number[] = [];
    for (let i = 0; i < count; i++) {
      const h = i * HEAD, cx = heads[h + Head.cx], sy = heads[h + Head.sy], cz = heads[h + Head.cz];
      const solid = heads[h + Head.solid], cutout = heads[h + Head.cutout], blended = heads[h + Head.blended];
      if (this.gone.size && this.gone.has(`${cx},${sy},${cz}`)) {
        // under way when it was let go: the worker does not count on it any more, and would not say when it is out of date;
        // or it came again too late, when the camera had gone on, and the worker has to hear that it is not here
        if (solid + cutout + blended && !this.visibility.reaches(cx, sy, cz)) { unseen.push(cx, sy, cz); continue; }
        this.gone.delete(`${cx},${sy},${cz}`);
      }
      this.arena.put(cx, sy, cz, heads[h + Head.version], from, heads[h + Head.at], solid, cutout, blended, heads[h + Head.order]);
      if (solid + cutout + blended) this.visibility.has(cx, sy, cz);
    }
    this.options.recycle(words);
    if (unseen.length) this.options.forget(Int32Array.from(unseen));
  }

  private reorder(list: Int32Array): void {
    for (let i = 0; i < list.length; i += 5 + list[i + 4]) this.arena.reorder(list[i], list[i + 1], list[i + 2], list[i + 3], list, i + 5, list[i + 4]);
  }

  /** Lets go of meshes nobody has been able to see for a while when there are many, and gives spare room back. */
  private sweep(now: number): void {
    const { arena, visibility, options: { keep = KEEP_BYTES, forget } } = this;
    this.device.gl.bindVertexArray(null);
    if (now - this.sweptAt >= SWEEP_MS) {
      this.sweptAt = now;
      const old: Array<{ mesh: Mesh; cx: number; sy: number; cz: number }> = [];
      let over = arena.used - keep;
      arena.each((mesh, cx, sy, cz) => {
        // (in rock everything counts as reached, there only what was in the picture has been seen; without the graph all is wanted)
        if (!visibility.graph || (!visibility.isOpen && visibility.reaches(cx, sy, cz))) mesh.seen = now; else if (over > 0 && now - mesh.seen > KEEP_MS) old.push({ mesh, cx, sy, cz });
      });
      const gone: number[] = [];
      for (const { mesh, cx, sy, cz } of old.sort((a, b) => a.mesh.seen - b.mesh.seen)) {
        if (over <= 0) break;
        over -= (mesh.solid + mesh.cutout + mesh.blended) * QUAD_BYTES;
        arena.remove(cx, sy, cz);
        gone.push(cx, sy, cz);
        this.gone.add(`${cx},${sy},${cz}`);
      }
      if (gone.length) forget(Int32Array.from(gone));
    }
    if (!this.waiting.length && now - this.uploadsAt > QUIET_MS) arena.pack();
  }

  // ---- the picture

  prepare(f: Frame): void {
    this.uploaded = 0;
    this.take(f.now);
    this.sweep(f.now);
    this.textures.tick(f.tick);
    this.lightmap.update(f);
    this.regions.length = 0;
    this.sections = 0;
    if (!f.self) { f.visible.count = 0; return; }
    const { x, y, z } = f.cam;
    f.visible = this.visibility.update(f, this.around.opaqueAt(x, y, z), f.env.air.reach + 16);
    const want = this.visibility.want(f);
    if (want) this.options.want(want);
    this.list(f);
  }

  /** After prepare(): the draw lists for another look at the same moment (extras/second.ts), and then once more for the picture itself. */
  glance(f: Frame): void {
    this.regions.length = 0;
    this.sections = 0;
    f.visible = this.visibility.update(f, this.around.opaqueAt(f.cam.x, f.cam.y, f.cam.z), f.env.air.reach + 16);
    this.list(f);
  }

  /** Shares the visible sections out to the draw lists of their regions. */
  private list(f: Frame): void {
    const { visible, cam } = f, { regions, arena } = this, frame = ++this.frame;
    const rx = Math.floor(cam.x / 128), ry = Math.floor((cam.y - this.minY) / 64), rz = Math.floor(cam.z / 128);
    let region: Region | undefined;
    for (let i = 0; i < visible.count; i++) {
      const cx = visible.cx[i], sy = visible.sy[i], cz = visible.cz[i];
      if (!region || region.rx !== cx >> 3 || region.ry !== sy >> 2 || region.rz !== cz >> 3) region = arena.region(cx >> 3, sy >> 2, cz >> 3);
      const mesh = region?.meshes[(cx & 7) | (cz & 7) << 3 | (sy & 3) << 6];
      if (!region || !mesh) continue;
      if (region.frame !== frame) {
        region.frame = frame;
        region.distance = Math.abs(region.rx - rx) + Math.abs(region.ry - ry) + Math.abs(region.rz - rz);
        for (const l of [region.solid, region.cutout, region.blended]) { l.n = l.quads = 0; l.from = l === region.blended ? l.counts.length : 0; }
        regions.push(region);
      }
      this.sections++;
      mesh.seen = f.now;
      if (mesh.solid) nearer(region.solid, mesh.solid, mesh.at);
      if (mesh.cutout) nearer(region.cutout, mesh.cutout, mesh.at + mesh.solid);
      if (mesh.blended) farther(region.blended, mesh.blended, mesh.order);
    }
    // a line from the camera goes through the regions in this order too, so the far ones are really behind the near ones
    regions.sort((a, b) => a.distance - b.distance);
  }

  /** The solid and the cut-out pass. */
  draw(f: Frame): void {
    const { gl } = this.device;
    this.drawn = 0; this.quads = 0;
    gl.disable(gl.BLEND);
    gl.depthMask(true);
    this.pass(f, 'solid');
    this.pass(f, 'cutout');
  }

  /** Water, ice and stained glass: after everything they may be in front of. */
  drawTranslucent(f: Frame): void {
    const { gl } = this.device;
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA);
    gl.depthMask(false);
    this.pass(f, 'blended');
    gl.depthMask(true);
    gl.disable(gl.BLEND);
  }

  private pass(f: Frame, pass: Pass): void {
    if (this.options.skip?.has(pass === 'blended' ? 'translucent' : pass) || !this.regions.length) return;
    const { gl, multiDraw } = this.device, { program, u } = this.programs[pass], { regions } = this, { cam } = f, blended = pass === 'blended';
    const bx = Math.floor(cam.x), by = Math.floor(cam.y), bz = Math.floor(cam.z);
    gl.useProgram(program);
    gl.uniformMatrix4fv(u.u_viewProj, false, f.viewProj);
    gl.uniform3f(u.u_eye, cam.x - bx, cam.y - by, cam.z - bz);
    this.lightmap.bind(LIGHT_UNIT);
    this.textures.bind(BLOCK_UNIT);
    gl.enable(gl.CULL_FACE);
    for (let i = 0; i < regions.length; i++) {
      const r = regions[blended ? regions.length - 1 - i : i], { counts, offsets, from, n, quads } = r[pass];
      if (!n) continue;
      gl.uniform3f(u.u_region, r.rx * 128 - bx, this.minY + r.ry * 64 - by, r.rz * 128 - bz);
      gl.bindVertexArray(blended ? r.blendedVao : r.vao);
      if (multiDraw) { multiDraw.multiDrawElementsWEBGL(gl.TRIANGLES, counts, from, gl.UNSIGNED_INT, offsets, from, n); this.drawn++; }
      else { for (let k = from; k < from + n; k++) gl.drawElements(gl.TRIANGLES, counts[k], gl.UNSIGNED_INT, offsets[k]); this.drawn += n; }
      this.quads += quads;
    }
    gl.bindVertexArray(null);
    gl.activeTexture(gl.TEXTURE0);
  }

  // ---- the context

  dispose(): void {
    this.arena.dispose();
    for (const pass of PASSES) this.device.gl.deleteProgram(this.programs[pass].program);
  }

  /** A new context: nothing of the old one is left to free. The textures and the lightmap are made again here too. */
  restore(): void {
    this.device = this.device.again();
    this.textures.restore(this.device);
    this.lightmap.restore(this.device.gl);
    this.arena = new Arena(this.device.gl);
    this.programs = this.compile();
    this.options.again();
  }
}

/** Whether a batch has a mesh of a column. */
function holds({ heads, count }: MeshBatch, cx: number, cz: number): boolean {
  for (let h = 0; h < count * HEAD; h += HEAD) if (heads[h + Head.cx] === cx && heads[h + Head.cz] === cz) return true;
  return false;
}

/** Adds a range of quads behind the ones that are there. */
function nearer(l: DrawList, quads: number, at: number): void {
  l.counts[l.n] = quads * 6; l.offsets[l.n] = at * 24;
  l.n++; l.quads += quads;
}
/** Adds a range of quads in front of the ones that are there: sections come near to far and are drawn far to near. */
function farther(l: DrawList, quads: number, at: number): void {
  l.from--;
  l.counts[l.from] = quads * 6; l.offsets[l.from] = at * 24;
  l.n++; l.quads += quads;
}
