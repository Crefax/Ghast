/**
 * Which sections can be seen: those a straight line from the camera can reach through the open cells of the sections
 * between (the worker says which sides of a section see each other, world/connectivity.ts), and of them those in the
 * view frustum. Everything it leaves out is behind solid blocks: the picture is the same without it (no GL here).
 *
 * A straight line never turns back on an axis, so it enters a section only through the up to three sides that face the
 * camera. Going through the grid outward from the camera on every axis, the sections a line can come from are always
 * done already, and one pass over the grid is enough. What is not loaded, and all that lies outside, is open space; so
 * the camera may be anywhere.
 */
import type { View } from '../camera.js';
import { boxVisible } from '../math.js';
import { ALL_LINKS, linkBit } from '../world/connectivity.js';

/** Sections of a picture, nearest first (by the distance in sections along the axes, the order in which they can hide each other). */
export class SectionList {
  cx = new Int32Array(256);
  sy = new Int32Array(256);
  cz = new Int32Array(256);
  count = 0;

  /** Room for `n`; what is in it is gone. */
  reserve(n: number): void {
    if (this.cx.length >= n) return;
    this.cx = new Int32Array(n * 2); this.sy = new Int32Array(n * 2); this.cz = new Int32Array(n * 2);
  }
}

/** How much the worker is to want each section (world/messages.ts, `want`). */
export interface Want { type: 'want'; cx: number; cz: number; width: number; data: Uint8Array }

/** What a frame is looked at from (frame.ts has it). */
export interface Eye { now: number; cam: View; planes: Float32Array }

interface Column { cx: number; cz: number; links: Uint16Array; drawn: Uint8Array }

const DOWN = 0, UP = 1, NORTH = 2, SOUTH = 3, WEST = 4, EAST = 5, ALL_SIDES = 63;
/** The sides (bits) one gets to from a set of sides, one by one: the pairs that connect side `from` to side `to`. */
const PAIR = Array.from({ length: 36 }, (_, i) => (Math.floor(i / 6) === i % 6 ? 0 : linkBit(Math.floor(i / 6), i % 6)));

/** The sides a line that came in through `entered` can leave a section by. */
function exitsOf(entered: number, links: number): number {
  if (!entered || !links) return 0;
  if (links === ALL_LINKS) return ALL_SIDES;
  let out = 0;
  for (let from = 0; from < 6; from++) if (entered >> from & 1) for (let to = 0; to < 6; to++) if (links & PAIR[from * 6 + to]) out |= 1 << to;
  return out;
}

/** The numbers `from`..`to` - 1, first those from `at` upwards, then those below it downwards. */
function outward(out: Int32Array, at: number, from: number, to: number): void {
  let n = 0;
  for (let v = Math.max(from, Math.min(at, to)); v < to; v++) out[n++] = v;
  for (let v = Math.min(to, at) - 1; v >= from; v--) out[n++] = v;
}

/** The new order of `want` goes to the worker this often at most, in ms. */
const WANT_MS = 100;

export class Visibility {
  /** False: everything in the frustum is seen (to compare pictures). */
  graph = true;
  private rows = 1;
  private minY = 0;
  private readonly columns = new Map<number, Column>();
  private changed = true;

  // the grid: the box of the loaded columns, cells by ((x + width * z) * rows + sy)
  private x0 = 0;
  private z0 = 0;
  private width = 0;
  private depth = 0;
  private grid: Array<Column | null> = [];
  /** Per cell the sides one can leave it by, and whether one gets there at all. */
  private exits = new Uint8Array(0);
  private reached = new Uint8Array(0);
  private orderX = new Int32Array(0);
  private orderZ = new Int32Array(0);
  private orderY = new Int32Array(0);

  /** Where the pass began, and whether it was one. */
  private at = { cx: NaN, sy: NaN, cz: NaN, open: false };
  /** What it reached and what there is to draw of it, nearest first. */
  private readonly all = new SectionList();
  private counts = new Int32Array(0);
  /** The sections in view. */
  readonly list = new SectionList();

  /** Sections farther away on x or z than so many blocks are not meshed: the view distance that was chosen (ui/quality.ts). */
  farthest = Infinity;
  /** Where the camera of the last update() was. */
  private camX = 0;
  private camZ = 0;
  private sent: Want | null = null;
  private sentAt = -Infinity;
  /** Passes over the grid so far, for the statistics. */
  passes = 0;

  /** Another world: its bottom and its height in sections. */
  configure(minY: number, rows: number): void { this.minY = minY; this.rows = rows; this.clear(); }

  /** The same world from nothing. */
  clear(): void {
    this.columns.clear();
    this.changed = true;
    this.sent = null;
    this.list.count = this.all.count = 0;
  }

  private key(cx: number, cz: number): number { return (cx + 0x400000) * 0x800000 + cz + 0x400000; }

  /** Per row of a column which sides see each other, and whether there is anything to draw. */
  links(cx: number, cz: number, links: Uint16Array, drawn: Uint8Array): void {
    this.columns.set(this.key(cx, cz), { cx, cz, links, drawn });
    this.changed = true;
  }

  /** A section has a mesh: an edit put something where nothing was. */
  has(cx: number, sy: number, cz: number): void {
    const c = this.columns.get(this.key(cx, cz));
    if (c && !c.drawn[sy]) { c.drawn[sy] = 1; this.changed = true; }
  }

  drop(cx: number, cz: number): void { if (this.columns.delete(this.key(cx, cz))) this.changed = true; }

  /**
   * The sections in view, into {@link list}. `inside`: the camera is in an opaque block, where one sees out in every
   * direction; `far`: how many blocks away on x or z a section may be.
   */
  update(eye: Eye, inside: boolean, far: number): SectionList {
    const { cam } = eye;
    this.camX = cam.x; this.camZ = cam.z;
    const cx = Math.floor(cam.x / 16), cz = Math.floor(cam.z / 16), sy = Math.floor((cam.y - this.minY) / 16), { at } = this;
    const open = inside || !this.graph;
    if (this.changed || at.open !== open || at.cx !== cx || at.sy !== sy || at.cz !== cz) {
      if (this.changed) this.layOut();
      at.cx = cx; at.sy = sy; at.cz = cz; at.open = open;
      this.changed = false;
      this.passes++;
      if (open) this.reached.fill(1, 0, this.width * this.depth * this.rows); else this.walk(cx, sy, cz);
      this.collect(cx, sy, cz);
    }
    return this.cull(eye, far);
  }

  /** The grid around the loaded columns. */
  private layOut(): void {
    let x0 = Infinity, x1 = -Infinity, z0 = Infinity, z1 = -Infinity;
    for (const c of this.columns.values()) { x0 = Math.min(x0, c.cx); x1 = Math.max(x1, c.cx); z0 = Math.min(z0, c.cz); z1 = Math.max(z1, c.cz); }
    if (x1 < x0) x0 = z0 = 0;
    const width = Math.max(0, x1 - x0 + 1), depth = Math.max(0, z1 - z0 + 1), cells = width * depth * this.rows;
    this.x0 = x0; this.z0 = z0; this.width = width; this.depth = depth;
    this.grid = new Array(width * depth).fill(null);
    for (const c of this.columns.values()) this.grid[c.cx - x0 + width * (c.cz - z0)] = c;
    if (this.exits.length < cells) { this.exits = new Uint8Array(cells); this.reached = new Uint8Array(cells); }
    if (this.orderX.length < width) this.orderX = new Int32Array(width);
    if (this.orderZ.length < depth) this.orderZ = new Int32Array(depth);
    if (this.orderY.length < this.rows) this.orderY = new Int32Array(this.rows);
  }

  /** Fills `exits` and `reached`. */
  private walk(cx: number, cy: number, cz: number): void {
    const { rows, width, depth, exits, reached, grid, orderX, orderY, orderZ } = this, atX = cx - this.x0, atZ = cz - this.z0;
    outward(orderX, atX, 0, width); outward(orderZ, atZ, 0, depth); outward(orderY, cy, 0, rows);
    const stepZ = width * rows;
    for (let j = 0; j < depth; j++) {
      const z = orderZ[j], dz = Math.sign(z - atZ), edgeZ = z - dz < 0 || z - dz >= depth;
      for (let i = 0; i < width; i++) {
        const x = orderX[i], dx = Math.sign(x - atX), edgeX = x - dx < 0 || x - dx >= width, column = grid[x + width * z], base = (x + width * z) * rows;
        for (let k = 0; k < rows; k++) {
          const y = orderY[k], dy = Math.sign(y - cy), c = base + y;
          if (!dx && !dy && !dz) { reached[c] = 1; exits[c] = ALL_SIDES; continue; }
          // a line comes in through a side that faces the camera when it can leave the section on that side
          let entered = 0;
          if (dx && (edgeX || exits[c - dx * rows] >> (dx > 0 ? EAST : WEST) & 1)) entered |= 1 << (dx > 0 ? WEST : EAST);
          if (dy && (y - dy < 0 || y - dy >= rows || exits[c - dy] >> (dy > 0 ? UP : DOWN) & 1)) entered |= 1 << (dy > 0 ? DOWN : UP);
          if (dz && (edgeZ || exits[c - dz * stepZ] >> (dz > 0 ? SOUTH : NORTH) & 1)) entered |= 1 << (dz > 0 ? NORTH : SOUTH);
          reached[c] = entered ? 1 : 0;
          exits[c] = exitsOf(entered, column ? column.links[y] : ALL_LINKS);
        }
      }
    }
  }

  /** What is reached and has something to draw, sorted by distance (counting: the distances are small numbers). */
  private collect(cx: number, cy: number, cz: number): void {
    const { rows, width, depth, reached, grid, all, x0, z0 } = this;
    const far = Math.max(Math.abs(cx - x0), Math.abs(cx - x0 - width)) + Math.max(Math.abs(cz - z0), Math.abs(cz - z0 - depth)) + Math.max(Math.abs(cy), Math.abs(cy - rows)) + 2;
    if (this.counts.length < far) this.counts = new Int32Array(far); else this.counts.fill(0);
    const { counts } = this;
    let n = 0;
    for (let pass = 0; pass < 2; pass++) {
      for (let z = 0, slot = 0; z < depth; z++) for (let x = 0; x < width; x++, slot++) {
        const column = grid[slot];
        if (!column) continue;
        const flat = Math.abs(column.cx - cx) + Math.abs(column.cz - cz);
        for (let y = 0; y < rows; y++) {
          if (!column.drawn[y] || !reached[slot * rows + y]) continue;
          const d = flat + Math.abs(y - cy);
          if (!pass) { counts[d]++; n++; continue; }
          const to = counts[d]++;
          all.cx[to] = column.cx; all.sy[to] = y; all.cz[to] = column.cz;
        }
      }
      if (pass) break;
      all.reserve(n);
      // numbers → where each distance begins
      for (let d = 0, sum = 0; d < counts.length; d++) { const c = counts[d]; counts[d] = sum; sum += c; }
    }
    all.count = n;
  }

  private inView(planes: Float32Array, cam: View, cx: number, sy: number, cz: number): boolean {
    // (a model may stand a block out of its section)
    const x = cx * 16 - cam.x, y = this.minY + sy * 16 - cam.y, z = cz * 16 - cam.z;
    return boxVisible(planes, x - 1, y - 1, z - 1, x + 17, y + 17, z + 17);
  }

  private cull({ cam, planes }: Eye, far: number): SectionList {
    const { all, list } = this;
    list.reserve(all.count);
    let n = 0;
    for (let i = 0; i < all.count; i++) {
      const cx = all.cx[i], sy = all.sy[i], cz = all.cz[i];
      if (Math.abs(cx * 16 + 8 - cam.x) > far + 8 || Math.abs(cz * 16 + 8 - cam.z) > far + 8 || !this.inView(planes, cam, cx, sy, cz)) continue;
      list.cx[n] = cx; list.sy[n] = sy; list.cz[n] = cz;
      n++;
    }
    list.count = n;
    return list;
  }

  /** Whether the section of a point may be seen (whatever the direction); true where nothing is known. */
  sees(x: number, y: number, z: number): boolean {
    const gx = Math.floor(x / 16) - this.x0, gz = Math.floor(z / 16) - this.z0, sy = Math.floor((y - this.minY) / 16);
    if (gx < 0 || gz < 0 || sy < 0 || gx >= this.width || gz >= this.depth || sy >= this.rows) return true;
    return this.grid[gx + this.width * gz] === null || this.reached[(gx + this.width * gz) * this.rows + sy] === 1;
  }

  /** Whether a column is within the chosen view distance of the camera (as cull() has it, whose `far` is a section more than the view). */
  private isNear(cx: number, cz: number): boolean {
    return Math.max(Math.abs(cx * 16 + 8 - this.camX), Math.abs(cz * 16 + 8 - this.camZ)) <= this.farthest + 24;
  }
  /** Whether a line from the camera can reach a section in the chosen view distance; all of those where the graph is off. */
  reaches(cx: number, sy: number, cz: number): boolean {
    const x = cx - this.x0, z = cz - this.z0;
    return this.isNear(cx, cz) && x >= 0 && z >= 0 && x < this.width && z < this.depth && sy < this.rows && this.reached[(x + this.width * z) * this.rows + sy] === 1;
  }
  /** The graph is off: the camera is in an opaque block. */
  get isOpen(): boolean { return this.at.open; }

  /** What the worker is to mesh by the last {@link update}, first what is in view; null when it knows (or was told a moment ago). */
  want({ now, cam, planes }: Eye): Want | null {
    const { rows, width, depth, grid, reached, sent } = this, size = Math.max(width, depth);
    // (a camera in rock sees all of the world, but it does not stay there: only what is before it)
    const rest = this.at.open && this.graph ? 0 : 1;
    if (this.changed || !size || (sent && now - this.sentAt < WANT_MS)) return null;
    const data = new Uint8Array(size * size * rows);
    let same = !!sent && sent.cx === this.x0 && sent.cz === this.z0 && sent.data.length === data.length;
    for (let z = 0; z < depth; z++) for (let x = 0; x < width; x++) {
      const column = grid[x + width * z];
      if (!column) continue;
      const near = this.isNear(column.cx, column.cz);
      for (let y = 0; y < rows; y++) {
        const to = (x + size * z) * rows + y;
        if (near && reached[(x + width * z) * rows + y]) data[to] = this.inView(planes, cam, column.cx, y, column.cz) ? 2 : rest;
        if (same && data[to] !== sent!.data[to]) same = false;
      }
    }
    if (same) return null;
    this.sentAt = now;
    return (this.sent = { type: 'want', cx: this.x0, cz: this.z0, width: size, data });
  }
}
