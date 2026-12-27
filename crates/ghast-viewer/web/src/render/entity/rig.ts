/**
 * A model that can be posed: the joints of a part tree (shared/entity-data.ts), and the vertices of its boxes.
 *
 * One rig serves every entity with that model: `reset`, let the pose turn the joints, and write the matrices out;
 * then the next entity. Lengths are pixels and y looks down, as in the data; what puts the model into the world is
 * the matrix `matrices` starts from.
 */
import type { Cube, Part, PartTree } from '../../shared/entity-data.js';

/** Numbers of a matrix here: three rows of four (the last row of an affine matrix is always 0 0 0 1). */
export const M34 = 12;
export type Mat34 = Float32Array<ArrayBufferLike>;

/** A part's place against its parent: first the scale, then the turns about x, y and z, then the way. */
export class Joint {
  x: number; y: number; z: number;
  rx: number; ry: number; rz: number;
  sx: number; sy: number; sz: number;
  /** Drawn, with its children. */
  visible: boolean;
  /** Only its children are drawn, not its own boxes. */
  bare: boolean;

  /** At rest. */
  private readonly x0: number; private readonly y0: number; private readonly z0: number;
  private readonly rx0: number; private readonly ry0: number; private readonly rz0: number;
  private readonly sx0: number; private readonly sy0: number; private readonly sz0: number;
  private readonly shown: boolean;

  constructor(readonly name = '', readonly index = -1, readonly parent = -1, { at = [0, 0, 0], rot = [0, 0, 0], scale = [1, 1, 1], hidden }: Partial<Part> = {}) {
    this.x = this.x0 = at[0]; this.y = this.y0 = at[1]; this.z = this.z0 = at[2];
    this.rx = this.rx0 = rot[0]; this.ry = this.ry0 = rot[1]; this.rz = this.rz0 = rot[2];
    this.sx = this.sx0 = scale[0]; this.sy = this.sy0 = scale[1]; this.sz = this.sz0 = scale[2];
    this.visible = this.shown = !hidden;
    this.bare = false;
  }

  reset(): void {
    this.x = this.x0; this.y = this.y0; this.z = this.z0;
    this.rx = this.rx0; this.ry = this.ry0; this.rz = this.rz0;
    this.sx = this.sx0; this.sy = this.sy0; this.sz = this.sz0;
    this.visible = this.shown;
    this.bare = false;
  }

  scale(k: number): void { this.sx = this.sy = this.sz = k; }

  /** Takes over another part's place and turn (a second skin over the first). */
  copy(o: Joint): void {
    this.x = o.x; this.y = o.y; this.z = o.z; this.rx = o.rx; this.ry = o.ry; this.rz = o.rz; this.sx = o.sx; this.sy = o.sy; this.sz = o.sz;
  }

  /** Turns the part further about its own axes, in the order given: `'yxz'` with three angles. */
  turn(axes: string, ...angles: number[]): void {
    let m = turned(IDENTITY3, this.rx, this.ry, this.rz);
    for (let i = 0; i < axes.length; i++) {
      const a = angles[i];
      m = turned(m, axes[i] === 'x' ? a : 0, axes[i] === 'y' ? a : 0, axes[i] === 'z' ? a : 0);
    }
    // back to angles about z, y and x
    this.ry = Math.asin(Math.max(-1, Math.min(1, -m[6])));
    this.rx = Math.atan2(m[7], m[8]);
    this.rz = Math.atan2(m[3], m[0]);
  }
}

const IDENTITY3 = [1, 0, 0, 0, 1, 0, 0, 0, 1];
/** m · Rz · Ry · Rx, three rows of three. */
function turned(m: number[], rx: number, ry: number, rz: number): number[] {
  const r = rotation(rx, ry, rz, []);
  return [0, 1, 2].flatMap((i) => [0, 1, 2].map((j) => m[i * 3] * r[j] + m[i * 3 + 1] * r[3 + j] + m[i * 3 + 2] * r[6 + j]));
}
function rotation(rx: number, ry: number, rz: number, out: number[]): number[] {
  const cx = Math.cos(rx), sx = Math.sin(rx), cy = Math.cos(ry), sy = Math.sin(ry), cz = Math.cos(rz), sz = Math.sin(rz);
  out[0] = cz * cy; out[1] = cz * sy * sx - sz * cx; out[2] = cz * sy * cx + sz * sx;
  out[3] = sz * cy; out[4] = sz * sy * sx + cz * cx; out[5] = sz * sy * cx - cz * sx;
  out[6] = -sy; out[7] = cy * sx; out[8] = cy * cx;
  return out;
}

/** out[o..] = parent[p..] · the joint's own matrix. */
export function jointMatrix(parent: Mat34, p: number, j: Joint, out: Mat34, o: number): void {
  let r0 = 1, r1 = 0, r2 = 0, r3 = 0, r4 = 1, r5 = 0, r6 = 0, r7 = 0, r8 = 1;
  const { rx, ry, rz, x, y, z } = j;
  if (ry === 0 && rz === 0) {
    // most parts do not turn at all, or are legs
    if (rx === 0 && j.sx === 1 && j.sy === 1 && j.sz === 1) {
      for (let i = 0; i < 12; i += 4) {
        const a = out[o + i] = parent[p + i], b = out[o + i + 1] = parent[p + i + 1], c = out[o + i + 2] = parent[p + i + 2];
        out[o + i + 3] = a * x + b * y + c * z + parent[p + i + 3];
      }
      return;
    }
    r4 = r8 = Math.cos(rx); r7 = Math.sin(rx); r5 = -r7;
  } else {
    const cx = Math.cos(rx), sx = Math.sin(rx), cy = Math.cos(ry), sy = Math.sin(ry), cz = Math.cos(rz), sz = Math.sin(rz);
    r0 = cz * cy; r1 = cz * sy * sx - sz * cx; r2 = cz * sy * cx + sz * sx;
    r3 = sz * cy; r4 = sz * sy * sx + cz * cx; r5 = sz * sy * cx - cz * sx;
    r6 = -sy; r7 = cy * sx; r8 = cy * cx;
  }
  if (j.sx !== 1 || j.sy !== 1 || j.sz !== 1) { r0 *= j.sx; r3 *= j.sx; r6 *= j.sx; r1 *= j.sy; r4 *= j.sy; r7 *= j.sy; r2 *= j.sz; r5 *= j.sz; r8 *= j.sz; }
  for (let i = 0; i < 12; i += 4) {
    const a = parent[p + i], b = parent[p + i + 1], c = parent[p + i + 2];
    out[o + i] = a * r0 + b * r3 + c * r6;
    out[o + i + 1] = a * r1 + b * r4 + c * r7;
    out[o + i + 2] = a * r2 + b * r5 + c * r8;
    out[o + i + 3] = a * x + b * y + c * z + parent[p + i + 3];
  }
}

export class Rig {
  readonly joints: Joint[];
  private readonly byName = new Map<string, Joint>();

  constructor(readonly tree: PartTree) {
    this.joints = tree.parts.map((p, i) => new Joint(p.name, i, p.parent ?? -1, p));
    // a name that is there twice means the part nearest to the root
    const depth = (j: Joint): number => (j.parent < 0 ? 0 : 1 + depth(this.joints[j.parent]));
    for (const j of [...this.joints].sort((a, b) => depth(a) - depth(b))) if (!this.byName.has(j.name)) this.byName.set(j.name, j);
  }

  get root(): Joint { return this.joints[0]; }
  has(name: string): boolean { return this.byName.has(name); }
  find(name: string): Joint | undefined { return this.byName.get(name); }
  /** A part by name. Where the model has none (a helmet has no legs) one that nobody sees, so poses need not ask. */
  joint(name: string): Joint { return this.byName.get(name) ?? new Joint(name); }
  /** `joint` for `prefix0`, `prefix1`, …, as many as there are. */
  row(prefix: string, from = 0): Joint[] {
    const out: Joint[] = [];
    for (let i = from; this.byName.has(prefix + i); i++) out.push(this.byName.get(prefix + i)!);
    return out;
  }

  reset(): void { for (const j of this.joints) j.reset(); }

  /** Writes a matrix per joint to `out` from number `at` on; `world` puts the root's space into the picture. Hidden parts are nothing. */
  matrices(world: Mat34, out: Mat34, at: number): void {
    const { joints } = this;
    for (let i = 0; i < joints.length; i++) {
      const j = joints[i], o = at + i * M34, p = j.parent;
      if (!j.visible || (p >= 0 && out[at + p * M34 + 3] === HIDDEN)) { out.fill(0, o, o + M34); out[o + 3] = HIDDEN; continue; }
      if (p < 0) jointMatrix(world, 0, j, out, o);
      else jointMatrix(out, at + p * M34, j, out, o);
    }
    for (const j of joints) if (j.bare) { const o = at + j.index * M34; out.fill(0, o, o + M34); out[o + 3] = HIDDEN; }
  }
}

/** Where the points of a hidden part are: all in one place, so nothing of it is drawn. */
export const HIDDEN = 1e9;

// ---- vertices ------------------------------------------------------------------------------------------

/** Bytes of a vertex: f32 x, y, z, u, v; i8 normal x, y, z; u8 part; u16 layer; u16 nothing. */
export const VERTEX = 28;

/** Corners of a box by bits: 1 = far in x, 2 = far in y, 4 = far in z. */
type Side = [bit: number, normal: [number, number, number], corners: [number, number, number, number]];
/**
 * Every side's corners in the order of its picture: left top, right top, right bottom, left bottom, as the table at
 * `Cube` (shared/entity-data.ts) says.
 */
const SIDES: Side[] = [
  [1, [0, -1, 0], [4, 5, 1, 0]], [2, [0, 1, 0], [6, 7, 3, 2]],
  [4, [0, 0, -1], [0, 1, 3, 2]], [8, [0, 0, 1], [5, 4, 6, 7]],
  [16, [-1, 0, 0], [4, 0, 2, 6]], [32, [1, 0, 0], [1, 5, 7, 3]],
];

/** Vertices of any model, triangles, written one after the other. */
export class VertexWriter {
  private bytes = new ArrayBuffer(VERTEX * 1024);
  private f = new Float32Array(this.bytes);
  private i8 = new Int8Array(this.bytes);
  private u8 = new Uint8Array(this.bytes);
  private u16 = new Uint16Array(this.bytes);
  count = 0;

  vertex(x: number, y: number, z: number, u: number, v: number, nx: number, ny: number, nz: number, part = 0, layer = 0): void {
    if ((this.count + 1) * VERTEX > this.bytes.byteLength) this.grow();
    const at = this.count++ * VERTEX, w = at / 4;
    this.f[w] = x; this.f[w + 1] = y; this.f[w + 2] = z; this.f[w + 3] = u; this.f[w + 4] = v;
    this.i8[at + 20] = Math.round(nx * 127); this.i8[at + 21] = Math.round(ny * 127); this.i8[at + 22] = Math.round(nz * 127);
    this.u8[at + 23] = part;
    this.u16[(at + 24) / 2] = layer;
  }

  private grow(): void {
    const old = this.u8;
    this.bytes = new ArrayBuffer(this.bytes.byteLength * 2);
    this.f = new Float32Array(this.bytes); this.i8 = new Int8Array(this.bytes); this.u8 = new Uint8Array(this.bytes); this.u16 = new Uint16Array(this.bytes);
    this.u8.set(old);
  }

  data(from = 0): Uint8Array { return this.u8.subarray(from * VERTEX, this.count * VERTEX); }

  /** The boxes of a tree. uv are fractions of the tree's texture size. */
  tree(t: PartTree): void { t.parts.forEach((p, i) => p.cubes?.forEach((c) => this.cube(c, i, t.size))); }

  cube(c: Cube, part: number, [tw, th]: readonly [number, number]): void {
    const [w, h, d] = c.size, [gx, gy, gz] = c.grow ?? [0, 0, 0], [U, V] = c.uv, [ku, kv] = c.uvScale ?? [1, 1];
    let x0 = c.from[0] - gx, x1 = c.from[0] + w + gx;
    const y0 = c.from[1] - gy, y1 = c.from[1] + h + gy, z0 = c.from[2] - gz, z1 = c.from[2] + d + gz;
    if (c.mirror) [x0, x1] = [x1, x0];
    /** Left, top, right, bottom of each side's picture. */
    const uv: Record<number, [number, number, number, number]> = {
      1: [U + d, V, U + d + w, V + d], 2: [U + d + w, V, U + d + 2 * w, V + d],
      4: [U + d, V + d, U + d + w, V + d + h], 8: [U + 2 * d + w, V + d, U + 2 * d + 2 * w, V + d + h],
      16: [U, V + d, U + d, V + d + h], 32: [U + d + w, V + d, U + 2 * d + w, V + d + h],
    };
    for (const [bit, n, corners] of SIDES) {
      if (c.sides !== undefined && !(c.sides & bit)) continue;
      const [u0, v0, u1, v1] = uv[bit], nx = c.mirror ? -n[0] : n[0];
      const at = (i: number) => {
        const k = corners[i];
        this.vertex(k & 1 ? x1 : x0, k & 2 ? y1 : y0, k & 4 ? z1 : z0, (i === 1 || i === 2 ? u1 : u0) / (tw * ku), (i > 1 ? v1 : v0) / (th * kv), nx, n[1], n[2], part);
      };
      // counterclockwise seen from outside: the pictures lie inside out except the bottom's, and mirrored it is the other way round
      for (const i of (bit === 2) !== !!c.mirror ? [0, 1, 2, 0, 2, 3] : [0, 2, 1, 0, 3, 2]) at(i);
    }
  }
}
