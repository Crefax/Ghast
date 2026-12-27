/**
 * Block models → quads in flat tables. A quad is baked once per (model, rotation) and layer rule, on first use;
 * the mesher then only adds the block's position and its light.
 */
import type { AlphaClass, BlockElement, BlockFace, BlockModel, Dir, ElementRotation, ModelRef } from '../shared/data.js';
import { AXIS, DX, DY, DZ, FACE_CORNERS, UP } from './geometry.js';
import { NO_MIPS, packUv, packXY, packZ } from './vertex.js';

type V3 = [number, number, number];
const DIRS: Dir[] = ['down', 'up', 'north', 'south', 'west', 'east'];

/** Layer rules of a block: its faces' own class, or one for the whole block (`BlockInfo.layer`). */
export type LayerRule = 0 | 1 | 2 | 3 | undefined;

/** Bits of {@link Quads.info}. */
export const Q = {
  /** 0..2: the direction the quad looks in; 3..5: the one it is shaded as. */
  dir: 0, shade: 3,
  /** 6..8: hidden by the neighbour in this direction, 7 for none. */
  cull: 6, noCull: 7,
  /** 9..10: pass (0 solid, 1 cut out, 2 blended). */
  pass: 9,
  /** 11..14: tint index + 1. */
  tint: 11,
  /** 15..18: light of its own. */
  glow: 15,
  /** Parallel to the block's sides. */
  flat: 1 << 19,
  /** In the plane of the block's side. */
  outer: 1 << 20,
  /** Does not reach all four edges of the side. */
  partial: 1 << 21,
  /** The model has ambient occlusion. */
  smooth: 1 << 22,
} as const;

/** Every baked quad, by index. Grows; never shrinks until {@link clear}. */
export class Quads {
  count = 0;
  /** Four per quad: word 0 of the vertex with the position in the block, and its flag. */
  xy = new Uint32Array(4 * 1024);
  /** Four per quad: word 1, position and the texture's high bits. */
  z = new Uint32Array(4 * 1024);
  uv = new Uint32Array(4 * 1024);
  /** Word 3 without the colour. */
  texture = new Uint32Array(1024);
  info = new Uint32Array(1024);
  /** For partial quads: 16 weights in {@link weights}, four corners of the side for each vertex. */
  weightsAt = new Int32Array(1024);
  weights = new Float32Array(16 * 256);
  private weightCount = 0;

  clear(): void { this.count = 0; this.weightCount = 0; }

  add(b: BakedQuad, pass: number, noMips: boolean, layer: number): void {
    if (this.count === this.info.length) this.grow();
    const n = this.count++;
    const flag = noMips ? NO_MIPS : 0;
    for (let v = 0; v < 4; v++) {
      this.xy[n * 4 + v] = packXY(b.pos[v][0], b.pos[v][1]) | flag;
      this.z[n * 4 + v] = (packZ(b.pos[v][2]) | layer >>> 8 << 27) >>> 0;
      this.uv[n * 4 + v] = packUv(b.uv[v][0], b.uv[v][1]);
    }
    this.texture[n] = (layer & 255) << 24 >>> 0;
    this.info[n] = b.dir << Q.dir | b.shade << Q.shade | b.cull << Q.cull | pass << Q.pass | (b.tint + 1 & 15) << Q.tint | b.glow << Q.glow
      | (b.flat ? Q.flat : 0) | (b.outer ? Q.outer : 0) | (b.partial ? Q.partial : 0) | (b.smooth ? Q.smooth : 0);
    this.weightsAt[n] = -1;
    if (b.partial) {
      if ((this.weightCount + 1) * 16 > this.weights.length) this.weights = grown(this.weights);
      this.weights.set(cornerWeights(b), this.weightCount * 16);
      this.weightsAt[n] = this.weightCount++ * 16;
    }
  }

  private grow(): void {
    this.xy = grown(this.xy); this.z = grown(this.z); this.uv = grown(this.uv);
    this.texture = grown(this.texture); this.info = grown(this.info); this.weightsAt = grown(this.weightsAt);
  }
}

function grown<T extends Uint32Array | Int32Array | Float32Array>(a: T): T {
  const next = new (a.constructor as new (n: number) => T)(a.length * 2);
  next.set(a);
  return next;
}

export interface BakedQuad {
  /** In blocks. */
  pos: V3[];
  /** 0..1 over the texture. */
  uv: Array<[number, number]>;
  dir: number;
  shade: number;
  cull: number;
  tint: number;
  glow: number;
  texture: number;
  layer: AlphaClass;
  flat: boolean;
  outer: boolean;
  partial: boolean;
  smooth: boolean;
}

/** All quads of a model as a blockstates file places it. */
export function bakeModel(model: BlockModel, ref: ModelRef): BakedQuad[] {
  const turn = quarterTurns(ref);
  const out: BakedQuad[] = [];
  for (const e of model.elements) for (let d = 0; d < 6; d++) {
    const f = e.faces[DIRS[d]];
    const q = f && bakeFace(e, d, f, turn, !!ref.uvlock);
    if (q) { q.smooth = model.ao !== false; out.push(q); }
  }
  return out;
}

/** A turn by multiples of 90 degrees: x, then y, then z, each clockwise seen against its axis. */
function quarterTurns(ref: ModelRef): (v: V3) => V3 {
  const x = (ref.x ?? 0) / 90, y = (ref.y ?? 0) / 90, z = (ref.z ?? 0) / 90;
  return (v) => {
    let [a, b, c] = v;
    for (let i = 0; i < x; i++) [b, c] = [c, -b];
    for (let i = 0; i < y; i++) [a, c] = [-c, a];
    for (let i = 0; i < z; i++) [a, b] = [b, -a];
    return [a, b, c];
  };
}

function bakeFace(e: BlockElement, d: number, f: BlockFace, turn: (v: V3) => V3, uvlock: boolean): BakedQuad | null {
  const twist = e.rot && elementRotation(e.rot);
  let pos: V3[] = FACE_CORNERS[d].map((c) => {
    let p: V3 = [c[0] ? e.to[0] : e.from[0], c[1] ? e.to[1] : e.from[1], c[2] ? e.to[2] : e.from[2]];
    if (twist) p = twist(p);
    const v = turn([p[0] / 16 - 0.5, p[1] / 16 - 0.5, p[2] / 16 - 0.5]);
    return [v[0] + 0.5, v[1] + 0.5, v[2] + 0.5];
  });
  // a corner of the texture per vertex, `rot` steps further round
  const steps = (f.rot ?? 0) / 90;
  let uv = pos.map((_, i): [number, number] => {
    const k = i + steps & 3;
    return [f.uv[k < 2 ? 0 : 2] / 16, f.uv[k === 0 || k === 3 ? 1 : 3] / 16];
  });
  if (uvlock) uv = uv.map(c => lockUv(c, d, turn));
  const normal = cross(sub(pos[1], pos[0]), sub(pos[2], pos[0]));
  if (Math.hypot(...normal) < 1e-9) return null; // no area
  const dir = closestDir(normal);
  // the game numbers the corners by the side the quad ends up on; smooth light goes by these numbers
  if (!twist) [pos, uv] = canonical(pos, uv, dir);
  const min = [0, 1, 2].map(a => Math.min(...pos.map(p => p[a]))), max = [0, 1, 2].map(a => Math.max(...pos.map(p => p[a])));
  const through = AXIS[dir];
  const flat = max[through] - min[through] < 1e-5;
  const outer = flat && (dir & 1 ? max[through] > 0.9999 : min[through] < 1e-4);
  const partial = [0, 1, 2].some(a => a !== through && (min[a] >= 1e-4 || max[a] <= 0.9999));
  const shade = e.shadeAs ? DIRS.indexOf(e.shadeAs) : e.shade === false ? UP : dir;
  const cull = f.cull ? closestDir(turn([DX[DIRS.indexOf(f.cull)], DY[DIRS.indexOf(f.cull)], DZ[DIRS.indexOf(f.cull)]])) : Q.noCull;
  return { pos, uv, dir, shade, cull, tint: f.tint ?? -1, glow: e.glow ?? 0, texture: f.tex, layer: f.layer ?? 0, flat, outer, partial, smooth: true };
}

/** `ElementRotation` as a function of a corner (0..16). */
function elementRotation(r: ElementRotation): (v: V3) => V3 {
  const [ax, ay, az] = r.angles.map(a => a * Math.PI / 180);
  const cx = Math.cos(ax), sx = Math.sin(ax), cy = Math.cos(ay), sy = Math.sin(ay), cz = Math.cos(az), sz = Math.sin(az);
  const rotate = ([x, y, z]: V3): V3 => {
    const y1 = y * cx - z * sx, z1 = y * sx + z * cx;
    const x2 = x * cy + z1 * sy, z2 = z1 * cy - x * sy;
    return [x2 * cz - y1 * sz, x2 * sz + y1 * cz, z2];
  };
  const scale: V3 = [1, 1, 1];
  if (r.rescale) for (let a = 0; a < 3; a++) {
    const unit = rotate([a === 0 ? 1 : 0, a === 1 ? 1 : 0, a === 2 ? 1 : 0]);
    scale[a] = 1 / Math.max(...unit.map(Math.abs));
  }
  return (v) => {
    const t = rotate([(v[0] - r.origin[0]) * scale[0], (v[1] - r.origin[1]) * scale[1], (v[2] - r.origin[2]) * scale[2]]);
    return [t[0] + r.origin[0], t[1] + r.origin[1], t[2] + r.origin[2]];
  };
}

/** Where u and v grow on each side of a block when a texture lies on it unturned: axis and sign. */
const U_AXIS: ReadonlyArray<V3> = [[1, 0, 0], [1, 0, 0], [-1, 0, 0], [1, 0, 0], [0, 0, 1], [0, 0, -1]];
const V_AXIS: ReadonlyArray<V3> = [[0, 0, -1], [0, 0, 1], [0, -1, 0], [0, -1, 0], [0, -1, 0], [0, -1, 0]];

/**
 * `uvlock`: the texture stays aligned with the world while the model turns below it. The texture coordinate is
 * taken as a point of the side `d`, turned with the model and read on the side it arrives at.
 */
function lockUv([u, v]: [number, number], d: number, turn: (v: V3) => V3): [number, number] {
  const p = turn([0, 1, 2].map(a => U_AXIS[d][a] * (u - 0.5) + V_AXIS[d][a] * (v - 0.5)) as V3);
  const side = closestDir(turn([DX[d], DY[d], DZ[d]]));
  return [dot(U_AXIS[side], p) + 0.5, dot(V_AXIS[side], p) + 0.5];
}

/** The four vertices in the order of the side's own corners. */
function canonical(pos: V3[], uv: Array<[number, number]>, dir: number): [V3[], Array<[number, number]>] {
  const min = [0, 1, 2].map(a => Math.min(...pos.map(p => p[a]))), max = [0, 1, 2].map(a => Math.max(...pos.map(p => p[a])));
  const left = [0, 1, 2, 3];
  const order = FACE_CORNERS[dir].map((c) => {
    const at = left.findIndex(i => [0, 1, 2].every(a => Math.abs(pos[i][a] - (c[a] ? max[a] : min[a])) < 1e-6));
    return left.splice(Math.max(0, at), 1)[0];
  });
  return [order.map(i => pos[i]), order.map(i => uv[i])];
}

/**
 * Smooth light of a quad that covers only a part of the side: each vertex mixes the light of the side's four
 * corners by where it lies between them. Four weights per vertex, corners numbered as the vertices of a full
 * side; the position is the corner of the quad's bounds the vertex number stands for.
 */
function cornerWeights(q: BakedQuad): Float32Array {
  const out = new Float32Array(16), corners = FACE_CORNERS[q.dir], through = AXIS[q.dir];
  const [a, b] = [0, 1, 2].filter(i => i !== through);
  const min = [0, 1, 2].map(i => Math.min(...q.pos.map(p => p[i]))), max = [0, 1, 2].map(i => Math.max(...q.pos.map(p => p[i])));
  for (let v = 0; v < 4; v++) {
    const pa = corners[v][a] ? max[a] : min[a], pb = corners[v][b] ? max[b] : min[b];
    for (let c = 0; c < 4; c++) out[v * 4 + c] = (corners[c][a] ? pa : 1 - pa) * (corners[c][b] ? pb : 1 - pb);
  }
  return out;
}

const sub = (a: V3, b: V3): V3 => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
const dot = (a: V3, b: V3): number => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const cross = (a: V3, b: V3): V3 => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];

/** The side a normal points to most; the first one in the order of directions when two are equally close. */
export function closestDir(n: V3): number {
  let best = UP, most = 1e-9;
  for (let d = 0; d < 6; d++) {
    const v = n[0] * DX[d] + n[1] * DY[d] + n[2] * DZ[d];
    if (v > most + 1e-9) { most = v; best = d; }
  }
  return best;
}
