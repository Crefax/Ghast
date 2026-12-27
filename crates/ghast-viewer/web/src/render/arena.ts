/// <reference lib="dom" />
/**
 * Where the meshes of the world lie on the GPU. A region of 8 x 4 x 8 sections shares one vertex buffer (the vertex
 * says which section it is of, world/vertex.ts), so everything of a region is drawn by one call. In the buffer every
 * section has a slot with its solid, cut-out and blended quads, one after the other. Blended quads are drawn in an
 * order of their own, from a second index buffer of the region.
 */
import { Upload } from './gl.js';
import { QUAD_BYTES, QUAD_WORDS, REGION_X, REGION_Y, REGION_Z, VERTEX_BYTES, sectionInRegion } from '../world/vertex.js';

/** Which parts of a buffer are free, in units of whatever it holds. The first gap that is large enough is taken. */
export class Slots {
  /** The gaps by position. */
  private readonly at: number[] = [];
  private readonly length: number[] = [];
  private size = 0;
  /** Units in use. */
  used = 0;

  get capacity(): number { return this.size; }
  /** From here on everything is free. */
  get end(): number {
    const last = this.at.length - 1;
    return last >= 0 && this.at[last] + this.length[last] === this.size ? this.at[last] : this.size;
  }

  /** The start of `n` units, or -1 when no gap is that large. */
  take(n: number): number {
    for (let i = 0; i < this.at.length; i++) {
      if (this.length[i] < n) continue;
      const at = this.at[i];
      if (this.length[i] === n) { this.at.splice(i, 1); this.length.splice(i, 1); } else { this.at[i] += n; this.length[i] -= n; }
      this.used += n;
      return at;
    }
    return -1;
  }

  give(at: number, n: number): void {
    if (!n) return;
    this.used -= n;
    let i = 0;
    while (i < this.at.length && this.at[i] < at) i++;
    const before = i > 0 && this.at[i - 1] + this.length[i - 1] === at, after = i < this.at.length && at + n === this.at[i];
    if (before && after) { this.length[i - 1] += n + this.length[i]; this.at.splice(i, 1); this.length.splice(i, 1); }
    else if (before) this.length[i - 1] += n;
    else if (after) { this.at[i] = at; this.length[i] += n; }
    else { this.at.splice(i, 0, at); this.length.splice(i, 0, n); }
  }

  /** `used` units from the start on are taken, the rest up to `capacity` is free. */
  reset(capacity: number, used: number): void {
    this.at.length = this.length.length = 0;
    if (capacity > used) { this.at.push(used); this.length.push(capacity - used); }
    this.size = capacity; this.used = used;
  }

  /** Another capacity, not below {@link end}. */
  resize(capacity: number): void {
    const { end } = this;
    if (capacity < end) throw new Error(`slots: ${capacity} is below ${end}`);
    if (end < this.size) { this.at.pop(); this.length.pop(); }
    if (capacity > end) { this.at.push(end); this.length.push(capacity - end); }
    this.size = capacity;
  }
}

/** Buffers grow by a half (each time the GPU holds the old one and the new one for a moment) and in steps of so many units. */
const GRAIN = 256;
const rounded = (n: number): number => Math.ceil(n / GRAIN) * GRAIN;

/** A buffer that grows; what it holds stays where it is until {@link pack}. */
class Pool {
  readonly slots = new Slots();
  buffer: WebGLBuffer | null = null;

  /** `unit`: bytes; `moved`: the buffer is another object now. */
  constructor(private readonly gl: WebGL2RenderingContext, private readonly target: number, private readonly unit: number, private readonly moved: () => void) {}

  get bytes(): number { return this.slots.capacity * this.unit; }

  take(n: number): number {
    if (!n) return 0;
    const at = this.slots.take(n);
    if (at >= 0) return at;
    this.resize(rounded(Math.max(this.slots.end + n, this.slots.capacity * 1.5)));
    return this.slots.take(n);
  }

  /** So much of it is free that another buffer is worth it. */
  get loose(): boolean { return this.slots.capacity - rounded(this.slots.used) > Math.max(GRAIN, this.slots.capacity / 16); }

  /** Another buffer, just large enough for these ranges (by position, all there are), one behind the other: their new starts. */
  pack(ranges: ReadonlyArray<{ at: number; n: number }>): number[] {
    const { gl, target, unit } = this, old = this.buffer, starts: number[] = [];
    let used = 0;
    for (const { n } of ranges) { starts.push(used); used += n; }
    this.slots.reset(rounded(used), used);
    this.buffer = used ? gl.createBuffer() : null;
    if (used) {
      gl.bindBuffer(target, this.buffer);
      gl.bufferData(target, this.bytes, gl.STATIC_DRAW);
      gl.bindBuffer(gl.COPY_READ_BUFFER, old);
      // what lies together already goes in one piece
      for (let i = 0; i < ranges.length;) {
        const from = i, { at } = ranges[i];
        let end = at;
        while (i < ranges.length && ranges[i].at === end) end += ranges[i++].n;
        gl.copyBufferSubData(gl.COPY_READ_BUFFER, target, at * unit, starts[from] * unit, (end - at) * unit);
      }
      gl.bindBuffer(gl.COPY_READ_BUFFER, null);
    }
    if (old) gl.deleteBuffer(old);
    this.moved();
    return starts;
  }

  private resize(capacity: number): void {
    const { gl, target, unit } = this, keep = this.slots.end, old = this.buffer;
    this.buffer = gl.createBuffer();
    gl.bindBuffer(target, this.buffer);
    gl.bufferData(target, capacity * unit, gl.STATIC_DRAW);
    if (old && keep) {
      gl.bindBuffer(gl.COPY_READ_BUFFER, old);
      gl.copyBufferSubData(gl.COPY_READ_BUFFER, target, 0, 0, keep * unit);
      gl.bindBuffer(gl.COPY_READ_BUFFER, null);
    }
    if (old) gl.deleteBuffer(old);
    this.slots.resize(capacity);
    this.moved();
  }

  dispose(): void { this.gl.deleteBuffer(this.buffer); }
}

const INDEX_BYTES = 24; // six u32 per quad

/** Quads are the vertices 0 1 2 and 0 2 3 of four: one index buffer for the solid and cut-out quads of every region. */
class QuadIndex {
  readonly buffer: WebGLBuffer;
  private quads = 0;

  constructor(private readonly gl: WebGL2RenderingContext) { this.buffer = gl.createBuffer()!; }

  get bytes(): number { return this.quads * INDEX_BYTES; }

  ensure(quads: number): void {
    if (quads <= this.quads) return;
    const n = Math.ceil(quads / 16384) * 16384, index = new Uint32Array(n * 6), { gl } = this;
    for (let q = 0; q < n; q++) writeQuad(index, q * 6, q * 4);
    gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, this.buffer);
    gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, index, gl.STATIC_DRAW);
    this.quads = n;
  }
}

function writeQuad(index: Uint32Array, at: number, vertex: number): void {
  index[at] = vertex; index[at + 1] = vertex + 1; index[at + 2] = vertex + 2;
  index[at + 3] = vertex; index[at + 4] = vertex + 2; index[at + 5] = vertex + 3;
}

/** An order of quads, kept apart from the list it came in. */
function kept(list: Uint32Array | Int32Array, at: number, n: number): Uint32Array | Uint16Array {
  const part = list.subarray(at, at + n);
  return n < 65536 ? Uint16Array.from(part) : Uint32Array.from(part);
}

/** What one draw call of a region draws: index counts and byte offsets, from `from` on. */
export class DrawList {
  readonly counts = new Int32Array(REGION_X * REGION_Y * REGION_Z);
  readonly offsets = new Int32Array(REGION_X * REGION_Y * REGION_Z);
  from = 0;
  n = 0;
  quads = 0;
}

export interface Mesh {
  version: number;
  /** Its slot, in quads, and the numbers of quads in it. */
  at: number; solid: number; cutout: number; blended: number;
  /** The place of the blended ones in the index buffer, and their order, the farthest first (null: as they are). */
  order: number; farthest: Uint32Array | Uint16Array | null;
  /** When it could last be seen, ms (terrain.ts). */
  seen: number;
}

export class Region {
  /** By `sectionInRegion`. */
  readonly meshes: Array<Mesh | null> = new Array(REGION_X * REGION_Y * REGION_Z).fill(null);
  count = 0;
  readonly vao: WebGLVertexArrayObject;
  readonly blendedVao: WebGLVertexArrayObject;
  readonly vertices: Pool;
  readonly order: Pool;
  /** Filled for every picture (terrain.ts). */
  readonly solid = new DrawList();
  readonly cutout = new DrawList();
  readonly blended = new DrawList();
  /** The picture the lists are for, and the distance from the camera's region in regions. */
  frame = -1;
  distance = 0;

  /** `rx`, `ry`, `rz`: the section of its corner divided by the region's size. */
  constructor(private readonly gl: WebGL2RenderingContext, private readonly index: QuadIndex, readonly rx: number, readonly ry: number, readonly rz: number) {
    this.vao = gl.createVertexArray()!;
    this.blendedVao = gl.createVertexArray()!;
    this.vertices = new Pool(gl, gl.ARRAY_BUFFER, QUAD_BYTES, () => this.connect());
    this.order = new Pool(gl, gl.ELEMENT_ARRAY_BUFFER, INDEX_BYTES, () => this.connect());
  }

  get bytes(): number { return this.vertices.bytes + this.order.bytes; }

  private connect(): void {
    const { gl } = this;
    this.index.ensure(this.vertices.slots.capacity);
    for (const blended of [false, true]) {
      gl.bindVertexArray(blended ? this.blendedVao : this.vao);
      gl.bindBuffer(gl.ARRAY_BUFFER, this.vertices.buffer);
      if (this.vertices.buffer) { gl.enableVertexAttribArray(0); gl.vertexAttribIPointer(0, 4, gl.UNSIGNED_INT, VERTEX_BYTES, 0); }
      gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, blended ? this.order.buffer : this.index.buffer);
      gl.bindVertexArray(null);
    }
  }

  /** Moves the meshes together when much of the buffers is free; whether it did. `order` writes the indices of a mesh's blended quads. */
  pack(order: (mesh: Mesh) => void): boolean {
    if (!this.vertices.loose && !this.order.loose) return false;
    const all = this.meshes.filter(m => m !== null).sort((a, b) => a.at - b.at), blended = all.filter(m => m.blended).sort((a, b) => a.order - b.order);
    const at = this.vertices.pack(all.map(m => ({ at: m.at, n: m.solid + m.cutout + m.blended }))), first = this.order.pack(blended.map(m => ({ at: m.order, n: m.blended })));
    all.forEach((m, i) => { m.at = at[i]; });
    // (the indices name vertices, which have moved)
    blended.forEach((m, i) => { m.order = first[i]; order(m); });
    return true;
  }

  remove(id: number): void {
    const m = this.meshes[id];
    if (!m) return;
    this.vertices.slots.give(m.at, m.solid + m.cutout + m.blended);
    this.order.slots.give(m.order, m.blended);
    this.meshes[id] = null;
    this.count--;
  }

  dispose(): void {
    this.vertices.dispose(); this.order.dispose();
    this.gl.deleteVertexArray(this.vao); this.gl.deleteVertexArray(this.blendedVao);
  }
}

/** Highest number of regions above each other (a world is at most 4064 blocks high). */
const REGION_ROWS = 64;
/** A number for a region: rx and rz have 19 bits, which reaches beyond the world's border. */
const keyOf = (rx: number, ry: number, rz: number): number => ((rx + 0x40000) * 0x80000 + rz + 0x40000) * REGION_ROWS + ry;

/** Every mesh of the world. No vertex array may be bound when it is changed. */
export class Arena {
  private readonly regions = new Map<number, Region>();
  private readonly index: QuadIndex;
  private scratch = new Uint32Array(6 * 256);
  /** Sections that have a mesh. */
  count = 0;

  private readonly upload: Upload;

  constructor(private readonly gl: WebGL2RenderingContext) { this.index = new QuadIndex(gl); this.upload = new Upload(gl); }

  /** Bytes the buffers take on the GPU. */
  get bytes(): number {
    let sum = this.index.bytes;
    for (const r of this.regions.values()) sum += r.bytes;
    return sum;
  }

  region(rx: number, ry: number, rz: number): Region | undefined { return this.regions.get(keyOf(rx, ry, rz)); }
  private regionOf(cx: number, sy: number, cz: number): Region | undefined { return this.region(cx >> 3, sy >> 2, cz >> 3); }

  mesh(cx: number, sy: number, cz: number): Mesh | null { return this.regionOf(cx, sy, cz)?.meshes[sectionInRegion(cx, sy, cz)] ?? null; }

  /**
   * A section's mesh instead of the one before: `words` from `at` on hold the solid, cut-out and blended quads, and from
   * `order` on (-1: as they are) the numbers of the blended ones, the farthest first. Without quads it has no mesh.
   */
  put(cx: number, sy: number, cz: number, version: number, words: Uint32Array, at: number, solid: number, cutout: number, blended: number, order: number): void {
    const { gl } = this, id = sectionInRegion(cx, sy, cz), quads = solid + cutout + blended;
    let region = this.regionOf(cx, sy, cz);
    if (region?.meshes[id]) { region.remove(id); this.count--; }
    if (!quads) { if (region && !region.count) this.forget(region); return; }
    if (!region) { region = new Region(gl, this.index, cx >> 3, sy >> 2, cz >> 3); this.regions.set(keyOf(region.rx, region.ry, region.rz), region); }
    const slot = region.vertices.take(quads);
    this.upload.write(gl.ARRAY_BUFFER, region.vertices.buffer, slot * QUAD_BYTES, words, at, quads * QUAD_WORDS);
    const mesh: Mesh = { version, at: slot, solid, cutout, blended, order: region.order.take(blended), farthest: order < 0 ? null : kept(words, order, blended), seen: performance.now() };
    region.meshes[id] = mesh;
    region.count++;
    this.count++;
    if (blended) this.write(region, mesh);
  }

  /** Another order of a section's blended quads, if it is for the mesh that is here. */
  reorder(cx: number, sy: number, cz: number, version: number, list: Int32Array, at: number, n: number): void {
    const region = this.regionOf(cx, sy, cz), mesh = region?.meshes[sectionInRegion(cx, sy, cz)];
    if (!region || !mesh || mesh.version !== version || mesh.blended !== n) return;
    mesh.farthest = kept(list, at, n);
    this.write(region, mesh);
  }

  private write(region: Region, mesh: Mesh): void {
    const { gl } = this, { blended: n, farthest } = mesh, first = mesh.at + mesh.solid + mesh.cutout;
    if (this.scratch.length < n * 6) this.scratch = new Uint32Array(n * 9);
    for (let i = 0; i < n; i++) writeQuad(this.scratch, i * 6, (first + (farthest ? farthest[i] : i)) * 4);
    this.upload.write(gl.ELEMENT_ARRAY_BUFFER, region.order.buffer, mesh.order * INDEX_BYTES, this.scratch, 0, n * 6);
  }

  /** A column went. */
  drop(cx: number, cz: number): void {
    for (let ry = 0; ry < REGION_ROWS; ry++) {
      const region = this.region(cx >> 3, ry, cz >> 3);
      if (!region) continue;
      const before = region.count;
      for (let sy = 0; sy < REGION_Y; sy++) region.remove(sectionInRegion(cx, sy, cz));
      this.count -= before - region.count;
      if (!region.count) this.forget(region);
    }
  }

  private forget(region: Region): void { this.regions.delete(keyOf(region.rx, region.ry, region.rz)); region.dispose(); }

  /** Gives back the spare room of one region; false when there is none worth it. */
  pack(): boolean {
    for (const r of this.regions.values()) if (r.pack((m) => this.write(r, m))) return true;
    return false;
  }

  /** Bytes of the quads themselves, without spare room. */
  get used(): number {
    let quads = 0;
    for (const r of this.regions.values()) quads += r.vertices.slots.used;
    return quads * QUAD_BYTES;
  }

  /** Calls `f` with every mesh and its section. */
  each(f: (mesh: Mesh, cx: number, sy: number, cz: number) => void): void {
    for (const r of this.regions.values()) for (let id = 0; id < r.meshes.length; id++) {
      const m = r.meshes[id];
      if (m) f(m, r.rx * REGION_X + (id & 7), r.ry * REGION_Y + (id >> 6), r.rz * REGION_Z + (id >> 3 & 7));
    }
  }

  /** A section's mesh goes. */
  remove(cx: number, sy: number, cz: number): void {
    const region = this.regionOf(cx, sy, cz), id = sectionInRegion(cx, sy, cz);
    if (!region?.meshes[id]) return;
    region.remove(id);
    this.count--;
    if (!region.count) this.forget(region);
  }

  clear(): void {
    for (const r of this.regions.values()) r.dispose();
    this.regions.clear();
    this.count = 0;
  }

  dispose(): void { this.clear(); this.gl.deleteBuffer(this.index.buffer); this.upload.dispose(); }
}
