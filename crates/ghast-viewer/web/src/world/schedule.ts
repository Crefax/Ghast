/**
 * Which section is meshed next, and how meshes leave the worker.
 *
 * A column is meshed when all eight around it are there: only then are its light and its borders final. The
 * outermost columns never get there; they follow once nothing more is coming. Sections the page wants (its
 * visibility graph reaches them) go first, near before far; edited ones at once, all of an edit in one batch, so
 * that no gap shows between them. The page hands every batch's buffer back; with four under way the worker waits.
 * An edit does not wait for that, up to {@link EDITS_UNDER_WAY}: a page that has so many is not looking (its tab is in
 * the background) or cannot keep up. Then edits only note their sections, which go before all others once it is back.
 */
import type { Mesher } from './mesher.js';
import type { Pad } from './pad.js';
import { farToNear, quadCentres } from './sort.js';
import { Has, type Store } from './store.js';

/** One batch of meshes. `words` holds the quads (vertex.ts) and the lists below, `heads` {@link HEAD} numbers per section. */
export interface Batch { words: ArrayBuffer; heads: Int32Array; count: number }

/** Fields of a section in `heads`. */
export const Head = {
  cx: 0,
  /** Rows from the bottom of the world. */
  sy: 1,
  cz: 2,
  /** Counts up with every mesh of the section; an `orders` message names the mesh it is for. */
  version: 3,
  /** Where the section's quads begin, in u32: solid, then cut out, then blended ones. */
  at: 4,
  solid: 5, cutout: 6, blended: 7,
  /** Where the order of the blended quads begins (one u32 per quad, farthest first), or -1: as they are. */
  order: 8,
  /** Blocks the entity renderer draws: where they begin and how many, two u32 each (cell, server state). */
  entities: 9, entityCount: 10,
} as const;
export const HEAD = 11;

/** Bits of {@link Schedule.state}: waits for its mesh; the page has one; the page had one and threw it away. */
const Waiting = 1, Meshed = 2, Dropped = 4;

const BATCH_WORDS = 1 << 18, MAX_UNDER_WAY = 4, EDITS_UNDER_WAY = 8;
/** Sections of late edits go together up to this size: what the page uploads in one frame (terrain.ts). */
const LATE_WORDS = 3 * BATCH_WORDS;

export class Schedule {
  /** By section: {@link Waiting}, {@link Meshed}, {@link Dropped}. */
  private state = new Uint8Array(0);
  private version = new Uint16Array(0);
  /** By slot: columns that may be meshed. */
  private ready = new Uint8Array(0);
  /** How much the page wants each section, when it has said so: 0 not, 1 reached, 2 in view. */
  private want: { cx: number; cz: number; width: number; data: Uint8Array } | null = null;
  /** The columns at the rim may be meshed too: nothing more is coming. */
  private rim = false;
  /** Sections to mesh, best first, as sorted keys; read from the front. */
  private queue: Float64Array = new Float64Array(0);
  private head = 0;
  private stale = true;
  /** Edited sections there was no room for. */
  private readonly late = new Set<number>();
  private readonly pool: ArrayBuffer[] = [];
  private underWay = 0;
  private words = new Uint32Array(BATCH_WORDS);
  private length = 0;
  private heads: number[] = [];
  /** Blended quads that need an order, by section: their centres, and from where they were last sorted. */
  private readonly sorted = new Map<number, { centres: Float32Array; from: number }>();
  private readonly camera = { x: 0, y: 0, z: 0 };
  /** Where the camera was when the queue was made. */
  private readonly sortedFrom = { x: 0, y: 0, z: 0 };
  /** Sections meshed so far. */
  meshes = 0;

  constructor(private readonly store: Store, private readonly mesher: Mesher, private readonly pad: Pad) {}

  /** Forgets everything: a new world. Buffers still under way are welcome back but not waited for. */
  reset(): void {
    this.underWay = 0;
    const n = this.store.cells.length;
    this.state = new Uint8Array(n);
    this.version = new Uint16Array(n);
    this.ready = new Uint8Array(n / this.store.rows);
    this.want = null;
    this.rim = false;
    this.stale = true;
    this.late.clear();
    this.sorted.clear();
    this.length = 0;
    this.heads = [];
  }

  /** The store's grid grew. */
  renumber(moved: Int32Array): void {
    const { state, version, ready, want, rim, underWay } = this, sorted = [...this.sorted], late = [...this.late], { rows } = this.store;
    const to = (s: number): number => moved[Math.floor(s / rows)] * rows + s % rows;
    this.reset();
    Object.assign(this, { want, rim, underWay });
    moved.forEach((to, from) => {
      if (to < 0) return;
      this.ready[to] = ready[from];
      this.state.set(state.subarray(from * rows, from * rows + rows), to * rows);
      this.version.set(version.subarray(from * rows, from * rows + rows), to * rows);
    });
    for (const [s, v] of sorted) this.sorted.set(to(s), v);
    for (const s of late) this.late.add(to(s));
  }

  // ---- what happened ------------------------------------------------------------------------------------

  /** A column came (or came again): it waits for its neighbours, and what is already drawn next to it is drawn anew. */
  loaded(slot: number): void {
    const { store } = this, { rows } = store, cx = store.cx[slot], cz = store.cz[slot];
    this.rim = false;
    for (let s = slot * rows; s < (slot + 1) * rows; s++) this.wait(s);
    for (let dz = -1; dz <= 1; dz++) for (let dx = -1; dx <= 1; dx++) {
      const other = store.column(cx + dx, cz + dz);
      if (other < 0) continue;
      // (a column that is drawn stays so, also when it has lost a neighbour since)
      if (this.isComplete(cx + dx, cz + dz)) this.ready[other] = 1;
      if (other !== slot) this.again(other);
    }
    this.stale = true;
  }

  /** Every mesh of a column is out of date. */
  again(slot: number): void {
    const { rows } = this.store;
    for (let s = slot * rows; s < (slot + 1) * rows; s++) if (this.state[s] & Meshed) this.state[s] |= Waiting;
    this.stale = true;
  }

  /** A column went: nothing around it changes until something else comes. */
  unloaded(slot: number): void {
    const { rows, cx, cz } = this.store;
    for (let s = slot * rows; s < (slot + 1) * rows; s++) { this.state[s] = 0; this.sorted.delete(s); this.late.delete(s); }
    this.ready[slot] = 0;
    for (let dz = -1; dz <= 1; dz++) for (let dx = -1; dx <= 1; dx++) {
      const other = this.store.column(cx[slot] + dx, cz[slot] + dz);
      // what was whole stays so: it is drawn, or will be, with the neighbour it had
      if (other >= 0 && other !== slot && this.ready[other] === 1 && !this.isDrawn(other)) this.ready[other] = 0;
    }
  }

  private isDrawn(slot: number): boolean {
    const { rows } = this.store;
    for (let s = slot * rows; s < (slot + 1) * rows; s++) if (this.state[s] & (Meshed | Dropped)) return true;
    return false;
  }

  /** The page has no mesh of these sections any more (cx, sy, cz in turn): they are meshed again when it wants them. */
  forget(list: Int32Array): void {
    const { store } = this;
    for (let i = 0; i + 2 < list.length; i += 3) {
      const slot = store.column(list[i], list[i + 2]), sy = list[i + 1], s = slot * store.rows + sy;
      if (slot < 0 || sy < 0 || sy >= store.rows || !(this.state[s] & Meshed)) continue;
      this.state[s] = Dropped | (store.has[s] & Has.Drawn ? Waiting : 0);
      this.sorted.delete(s);
      this.late.delete(s);
      this.stale = true;
    }
  }

  /** Everything must be meshed again (options, colours). */
  everything(): void {
    for (let slot = 0; slot < this.ready.length; slot++) if (this.store.loaded[slot]) {
      for (let sy = 0; sy < this.store.rows; sy++) this.wait(slot * this.store.rows + sy);
    }
    this.stale = true;
  }

  /** Nothing more is coming for now: the columns at the rim are meshed with nothing beside them. */
  openRim(): void {
    if (this.rim) return;
    this.rim = true;
    this.stale = true;
  }
  get rimOpen(): boolean { return this.rim; }

  setWant(cx: number, cz: number, width: number, data: Uint8Array): void { this.want = { cx, cz, width, data }; this.stale = true; }

  private wait(s: number): void {
    // a section with nothing in it has no mesh; one that had some must hear of it
    if (this.store.has[s] & Has.Drawn || this.state[s] & Meshed) this.state[s] |= Waiting;
  }

  private isComplete(cx: number, cz: number): boolean {
    for (let dz = -1; dz <= 1; dz++) for (let dx = -1; dx <= 1; dx++) if (this.store.column(cx + dx, cz + dz) < 0) return false;
    return true;
  }

  // ---- what next ------------------------------------------------------------------------------------------

  /** The light and the neighbours of the section are as good as they get. */
  private isReady(s: number): boolean { return this.rim || this.ready[Math.floor(s / this.store.rows)] === 1; }

  /** How much the page wants a section: 0 not at all. */
  private rank(s: number): number {
    const { rows, cx, cz } = this.store, slot = Math.floor(s / rows), w = this.want;
    if (!w) return 1;
    const x = cx[slot] - w.cx, z = cz[slot] - w.cz;
    return x < 0 || z < 0 || x >= w.width || z >= w.width ? 0 : w.data[(x + w.width * z) * rows + s - slot * rows];
  }

  /** Sorts sections: in view first, then by distance in blocks, then any order: 1 + 20 + 24 bits. */
  private key(s: number, rank: number): number {
    const { rows, cx, cz, minY } = this.store, { camera } = this;
    const slot = Math.floor(s / rows), dx = cx[slot] * 16 + 8 - camera.x, dz = cz[slot] * 16 + 8 - camera.z, dy = minY + (s - slot * rows) * 16 + 8 - camera.y;
    return ((2 - rank) * 0x100000 + Math.min(0xfffff, Math.round(Math.hypot(dx, dy, dz) * 16))) * 0x1000000 + s;
  }

  private refill(): void {
    const keys: number[] = [];
    for (let s = 0; s < this.state.length; s++) {
      if (!(this.state[s] & Waiting) || !this.isReady(s)) continue;
      const rank = this.rank(s);
      if (rank) keys.push(this.key(s, rank));
    }
    this.queue = Float64Array.from(keys).sort();
    this.head = 0;
    this.stale = false;
    Object.assign(this.sortedFrom, this.camera);
  }

  /** The page has as many batches as it gets: edits wait too. */
  get behind(): boolean { return this.underWay >= EDITS_UNDER_WAY; }

  /** Something could be meshed right now. */
  get busy(): boolean {
    if (this.late.size && !this.behind) return true;
    if (this.underWay >= MAX_UNDER_WAY) return false;
    if (this.stale) this.refill();
    return this.head < this.queue.length;
  }

  /** Meshes for up to `ms` milliseconds or until a buffer is full, late edits first and together; null when there is nothing to do or no buffer free. */
  batch(ms: number): Batch | null {
    if (!this.behind) this.catchUp();
    if (this.heads.length || !this.busy) return this.take();
    const end = performance.now() + ms;
    while (this.head < this.queue.length) {
      const s = this.queue[this.head++] % 0x1000000;
      if (!(this.state[s] & Waiting)) continue;
      this.mesh(s);
      if (this.length > BATCH_WORDS * 3 / 4 || performance.now() >= end) break;
    }
    return this.take();
  }

  /**
   * Sections an edit touched. Those on the screen are meshed at once into one batch, and what is late with them; or they
   * are late too when the page is {@link behind}. The others wait their turn.
   */
  edited(sections: Iterable<number>): Batch | null {
    const { behind } = this;
    for (const s of sections) {
      if (!this.shows(s)) { this.wait(s); this.stale = true; }
      else if (behind) { this.wait(s); this.late.add(s); }
      else this.mesh(s);
    }
    if (!behind) this.catchUp();
    return this.take();
  }

  /** The page wants the section, and it could be meshed now. */
  private shows(s: number): boolean {
    return !!(this.state[s] & Meshed || (this.store.has[s] & Has.Drawn && this.isReady(s))) && this.rank(s) > 0;
  }

  /** Meshes late sections into the batch that is being made, as long as it is not too large for a frame. */
  private catchUp(): void {
    const keys: number[] = [];
    for (const s of this.late) {
      if (this.shows(s)) { keys.push(this.key(s, this.rank(s))); continue; }
      // nobody wants it any more: it waits its turn like the others
      this.late.delete(s);
      this.stale = true;
    }
    for (const k of keys.sort((a, b) => a - b)) { if (this.length >= LATE_WORDS) break; this.mesh(k % 0x1000000); }
  }

  private mesh(s: number): void {
    const { store, pad } = this;
    this.state[s] = Meshed;
    const slot = Math.floor(s / store.rows), sy = s - slot * store.rows, version = (this.version[s] = this.version[s] + 1 & 0xffff);
    this.sorted.delete(s);
    this.late.delete(s);
    this.meshes++;
    if (!(store.has[s] & Has.Drawn)) { this.heads.push(store.cx[slot], sy, store.cz[slot], version, 0, 0, 0, 0, -1, 0, 0); return; }
    pad.fill(store, s);
    const m = this.mesher.mesh(pad), [solid, cutout, blended] = m.passes, centres = quadCentres(blended);
    const order = centres && this.order(s, slot, sy, centres);
    const at = this.room(solid.length + cutout.length + blended.length + (order ? order.length : 0) + m.entities.length);
    let o = at;
    for (const part of m.passes) { this.words.set(part, o); o += part.length; }
    const orderAt = order ? o : -1;
    if (order) { this.words.set(order, o); o += order.length; }
    this.words.set(m.entities, o);
    this.heads.push(store.cx[slot], sy, store.cz[slot], version, at, solid.length / 16, cutout.length / 16, blended.length / 16, orderAt, o, m.entities.length / 2);
  }

  private room(n: number): number {
    const at = this.length;
    if (at + n > this.words.length) { const more = new Uint32Array(Math.max(this.words.length * 2, at + n)); more.set(this.words); this.words = more; }
    this.length = at + n;
    return at;
  }

  private take(): Batch | null {
    const count = this.heads.length / HEAD;
    if (!count) return null;
    const words = this.words.buffer as ArrayBuffer, heads = Int32Array.from(this.heads);
    this.words = new Uint32Array(this.pool.pop() ?? new ArrayBuffer(BATCH_WORDS * 4));
    this.length = 0;
    this.heads = [];
    this.underWay++;
    return { words, heads, count };
  }

  /** The page has uploaded a batch and gives its buffer back. */
  recycle(buffer: ArrayBuffer): void {
    this.underWay = Math.max(0, this.underWay - 1);
    if (this.pool.length < MAX_UNDER_WAY && buffer.byteLength >= BATCH_WORDS * 4) this.pool.push(buffer);
  }

  // ---- blended quads ------------------------------------------------------------------------------------------

  private order(s: number, slot: number, sy: number, centres: Float32Array): Uint16Array {
    const { store, camera } = this, x = camera.x - store.cx[slot] * 16, y = camera.y - store.minY - sy * 16, z = camera.z - store.cz[slot] * 16;
    this.sorted.set(s, { centres, from: sideOf(x, y, z) });
    return farToNear(centres, x, y, z);
  }

  /**
   * The camera moved. Returns new orders for blended quads: near sections whenever the camera changes its block,
   * far ones when it comes to see them from another side. Per section cx, sy, cz, the version of the mesh, the
   * number of quads and their order.
   */
  look(x: number, y: number, z: number): Int32Array | null {
    const { store, camera, sortedFrom: q } = this;
    const block = Math.floor(x) !== Math.floor(camera.x) || Math.floor(y) !== Math.floor(camera.y) || Math.floor(z) !== Math.floor(camera.z);
    if (Math.hypot(x - q.x, y - q.y, z - q.z) >= 8) this.stale = true;
    if (!block) return null;
    camera.x = x; camera.y = y; camera.z = z;
    const out: number[] = [];
    for (const [s, v] of this.sorted) {
      const slot = Math.floor(s / store.rows), sy = s - slot * store.rows;
      const dx = x - store.cx[slot] * 16, dy = y - store.minY - sy * 16, dz = z - store.cz[slot] * 16;
      const near = Math.abs(dx - 8) < 40 && Math.abs(dy - 8) < 40 && Math.abs(dz - 8) < 40, from = sideOf(dx, dy, dz);
      if (!near && from === v.from) continue;
      v.from = from;
      const order = farToNear(v.centres, dx, dy, dz);
      out.push(store.cx[slot], sy, store.cz[slot], this.version[s], order.length);
      for (const quad of order) out.push(quad);
    }
    return out.length ? Int32Array.from(out) : null;
  }
}

/** From which side a point sees a section: before, beside or behind it on each axis. */
function sideOf(x: number, y: number, z: number): number {
  const side = (v: number): number => (v < 0 ? 0 : v < 16 ? 1 : 2);
  return side(x) + 3 * side(y) + 9 * side(z);
}
