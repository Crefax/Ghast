/**
 * Sky and block light, computed here: the server's is not on the wire.
 *
 * Light loses at least one level per block, more in blocks that dim it, and is stopped by side shapes that
 * close the way between two cells. Full sky light goes straight down without loss through blocks that let it.
 * Each kind has two queues: `out` takes away what a removed source had lit, `in` spreads what is left and new.
 * The result does not depend on the order of the edits: it is what a computation from nothing gives (tested).
 */
import { StateFlag } from '../shared/data.js';
import { AIR, type States } from './states.js';
import { FULL_SKY, Has, type Store } from './store.js';

/**
 * Queue entries carry the level in bits 0..3. With this bit it is a source, and the cell takes the level first;
 * bits 5..7 hold 1 + the direction the light came from, 0 for none.
 */
const SOURCE = 16;

class Queue {
  count = 0;
  /** Section * 4096 + cell. */
  at = new Int32Array(1 << 14);
  level = new Uint8Array(1 << 14);
  push(at: number, level: number): void {
    if (this.count === this.at.length) {
      const a = new Int32Array(this.count * 2), l = new Uint8Array(this.count * 2);
      a.set(this.at); l.set(this.level);
      this.at = a; this.level = l;
    }
    this.at[this.count] = at;
    this.level[this.count++] = level;
  }
}

// a step from a cell in each direction: which bits decide whether it leaves the section, and where it lands
const MASK = [0xf00, 0xf00, 0xf0, 0xf0, 0xf, 0xf], EDGE = [0, 0xf00, 0, 0xf0, 0, 0xf];
const INSIDE = [-256, 256, -16, 16, -1, 1], ACROSS = [3840, -3840, 240, -240, 15, -15];

const SKY = 4, BLOCK = 0;

export class Light {
  private readonly states: States;
  private readonly out = [new Queue(), new Queue()];
  private readonly in = [new Queue(), new Queue()];
  /** Of the column being added: height above the bottom of the lowest cell in full sky light, by x | z << 4. */
  private readonly low = new Int16Array(256);
  private readonly above = new Uint16Array(256);

  constructor(private readonly store: Store, private readonly touched: Touched) { this.states = store.states; }

  /**
   * Takes back what a loaded column gave its neighbours, before other data for it is stored. A column that goes
   * for good keeps its light in the neighbours: the world does not end there. So what a source had lit beyond its
   * column stays when the source is removed while the column is away, until a block changes there or the neighbours
   * are loaded again: to take it back, each column that comes back would have to light all those around it anew.
   */
  withdraw(slot: number): void {
    const { store } = this, { rows } = store;
    for (let sy = 0; sy < rows; sy++) {
      const s = slot * rows + sy, light = store.light[s];
      if (!store.ownsLight[s] && light[0] === 0) continue;
      store.setUniformLight(s, 0);
      for (let d = 2; d < 6; d++) if (store.next[s * 6 + d] >= 0) for (let i = 0; i < 256; i++) {
        const c = sideCell(d, i), v = light[c];
        if (v >> 4) this.out[1].push(s * 4096 + c, v >> 4);
        if (v & 15) this.out[0].push(s * 4096 + c, v & 15);
      }
    }
    this.darken(SKY);
    this.darken(BLOCK);
  }

  /** Lights columns that were just stored, and their neighbours with them: the more at once, the less is done twice. */
  add(...slots: number[]): void {
    const { store, states } = this, { rows } = store;
    if (store.sky) for (const slot of slots) this.addSky(slot);
    for (const slot of slots) for (let sy = 0; sy < rows; sy++) {
      const s = slot * rows + sy;
      if (!(store.has[s] & Has.Glow)) continue;
      const p = store.palette[s], c = store.cells[s], { emission } = states;
      for (let i = 0; i < 4096; i++) { const e = emission[p[c[i]]]; if (e) this.in[0].push(s * 4096 + i, e | SOURCE); }
    }
    for (const slot of slots) for (let sy = 0; sy < rows; sy++) this.meet(slot * rows + sy);
    this.spread(SKY);
    this.spread(BLOCK);
  }

  /** Full sky light from the top of a column down to the first block that dims it. */
  private addSky(slot: number): void {
    const { store, states, low, above } = this, { rows } = store, top = rows * 16;
    const { dimSky, flags } = states, q = this.in[1];
    let left = 256;
    low.fill(top);
    above.fill(AIR);
    for (let sy = rows - 1; sy >= 0 && left; sy--) {
      const s = slot * rows + sy, base = sy * 16;
      if (!(store.has[s] & Has.Shade)) {
        if (left === 256) store.setUniformLight(s, FULL_SKY);
        else {
          const light = store.writableLight(s);
          for (let i = 0; i < 256; i++) if (low[i] === base + 16) for (let c = i; c < 4096; c += 256) light[c] = FULL_SKY;
        }
        for (let i = 0; i < 256; i++) if (low[i] === base + 16) { low[i] = base; above[i] = AIR; }
        continue;
      }
      const light = store.writableLight(s), p = store.palette[s], cells = store.cells[s];
      for (let y = 15; y >= 0 && left; y--) for (let i = 0; i < 256; i++) {
        if (low[i] !== base + y + 1) continue;
        const state = p[cells[i | y << 8]];
        if (dimSky[state] || (flags[state] | flags[above[i]]) & StateFlag.ShapeLight && states.stopsLight(above[i], state, 0)) { left--; continue; }
        light[i | y << 8] = FULL_SKY;
        low[i] = base + y;
        above[i] = state;
      }
    }
    // it goes on from the lowest cells, and sideways where a neighbour is darker at the same height
    const bottom = slot * rows * 4096;
    for (let i = 0; i < 256; i++) {
      const x = i & 15, z = i >> 4, from = low[i];
      if (from === top) { this.fromAbove(bottom + (top - 16) * 256 + (i | 15 << 8), this.stateAt(bottom + (top - 16) * 256 + (i | 15 << 8))); continue; }
      let to = from + 1;
      if (x > 0) to = Math.max(to, low[i - 1]);
      if (x < 15) to = Math.max(to, low[i + 1]);
      if (z > 0) to = Math.max(to, low[i - 16]);
      if (z < 15) to = Math.max(to, low[i + 16]);
      for (let y = from; y < to; y++) q.push(bottom + y * 256 + i, 15);
    }
  }

  private stateAt(at: number): number {
    const s = at >>> 12;
    return this.store.palette[s][this.store.cells[s][at & 4095]];
  }

  /** The open sky above the highest row shines on a cell there. */
  private fromAbove(at: number, state: number): void {
    if (this.states.stopsLight(AIR, state, 0)) return;
    const level = 15 - this.states.dimSky[state];
    if (level > 0) this.in[1].push(at, level | SOURCE);
  }

  /** Light crosses between a new section and its neighbours to the sides, whichever is brighter. */
  private meet(s: number): void {
    const { store } = this;
    for (let d = 2; d < 6; d++) {
      const t = store.next[s * 6 + d];
      if (t < 0) continue;
      const mine = store.light[s], theirs = store.light[t];
      if (mine === theirs) continue;
      for (let i = 0; i < 256; i++) {
        const c = sideCell(d, i), e = c + ACROSS[d], a = mine[c], b = theirs[e];
        if (a === b) continue;
        const skyA = a >> 4, skyB = b >> 4, blockA = a & 15, blockB = b & 15;
        if (skyA > skyB + 1) this.in[1].push(s * 4096 + c, skyA); else if (skyB > skyA + 1) this.in[1].push(t * 4096 + e, skyB);
        if (blockA > blockB + 1) this.in[0].push(s * 4096 + c, blockA); else if (blockB > blockA + 1) this.in[0].push(t * 4096 + e, blockB);
      }
    }
  }

  /** After a block changed (the store holds the new state). */
  change(s: number, cell: number, before: number, after: number): void {
    const { states, store } = this, shape = StateFlag.ShapeLight;
    const same = states.dimBlock[before] === states.dimBlock[after] && states.dimSky[before] === states.dimSky[after]
      && states.emission[before] === states.emission[after]
      && !((states.flags[before] | states.flags[after]) & shape && (states.cover[before] !== states.cover[after] || (states.flags[before] ^ states.flags[after]) & shape));
    if (same) return;
    const at = s * 4096 + cell;
    for (const shift of [BLOCK, SKY]) {
      const kind = shift >> 2;
      if (kind && !store.sky) continue;
      const level = store.light[s][cell] >> shift & 15;
      if (level) { this.put(s, cell, shift, 0); this.out[kind].push(at, level); }
      if (!kind) { if (states.emission[after]) this.in[0].push(at, states.emission[after] | SOURCE); }
      else if (store.next[s * 6 + 1] < 0 && cell >= 0xf00) this.fromAbove(at, after);
      for (let d = 0; d < 6; d++) {
        const out = (cell & MASK[d]) === EDGE[d], t = out ? store.next[s * 6 + d] : s;
        if (t < 0) continue;
        const e = cell + (out ? ACROSS[d] : INSIDE[d]), v = store.light[t][e] >> shift & 15;
        if (v > 1) this.in[kind].push(t * 4096 + e, v);
      }
      this.darken(shift);
      this.spread(shift);
    }
  }

  private put(s: number, cell: number, shift: number, level: number): void {
    const light = this.store.ownsLight[s] ? this.store.light[s] : this.store.writableLight(s);
    light[cell] = light[cell] & (shift ? 0x0f : 0xf0) | level << shift;
    this.touched.mark(s, cell);
  }

  /** Empties the `out` queue: clears every cell that can only have had its light from a removed one. */
  private darken(shift: number): void {
    const { store, states } = this, { light, next } = store, sky = shift === SKY;
    const out = this.out[shift >> 2], into = this.in[shift >> 2];
    for (let h = 0; h < out.count; h++) {
      const at = out.at[h], v = out.level[h], s = at >>> 12, c = at & 4095;
      for (let d = 0; d < 6; d++) {
        let t = s, e = c;
        if ((c & MASK[d]) === EDGE[d]) { t = next[s * 6 + d]; if (t < 0) continue; e += ACROSS[d]; } else e += INSIDE[d];
        const n = light[t][e] >> shift & 15;
        if (!n) continue;
        if (n < v || (sky && d === 0 && v === 15 && n === 15)) {
          this.put(t, e, shift, 0);
          out.push(t * 4096 + e, n);
          if (sky) { if (e >= 0xf00 && next[t * 6 + 1] < 0) this.fromAbove(t * 4096 + e, this.stateAt(t * 4096 + e)); } else {
            const glow = states.emission[store.palette[t][store.cells[t][e]]];
            if (glow) into.push(t * 4096 + e, glow | SOURCE);
          }
        } else into.push(t * 4096 + e, n);
      }
    }
    out.count = 0;
  }

  /** Empties the `in` queue: every cell passes on what it has. */
  private spread(shift: number): void {
    const { store, states } = this, { light, next, has, palette, cells } = store, { flags } = states;
    const sky = shift === SKY, q = this.in[shift >> 2], dim = sky ? states.dimSky : states.dimBlock;
    const shaped = StateFlag.ShapeLight;
    for (let h = 0; h < q.count; h++) {
      const at = q.at[h], s = at >>> 12, c = at & 4095, entry = q.level[h], v = entry & 15, now = light[s][c] >> shift & 15;
      if (now !== v) {
        if (now > v || !(entry & SOURCE)) continue;
        this.put(s, c, shift, v);
      }
      if (v < 2) continue;
      // (a section that shares its array has the same light everywhere, so nothing in it changes below)
      const mine = light[s], shade = has[s] & Has.Shade, from = shade ? palette[s][cells[s][c]] : AIR;
      // not back to where it came from
      for (let d = 0, back = (entry >> 5) - 1; d < 6; d++) {
        if (d === back) continue;
        let t = s, e = c, there = mine;
        if ((c & MASK[d]) === EDGE[d]) { t = next[s * 6 + d]; if (t < 0) continue; e += ACROSS[d]; there = light[t]; } else e += INSIDE[d];
        const old = there[e] >> shift & 15, straight = sky && d === 0 && v === 15;
        if (old >= v - 1 && !(straight && old < 15)) continue;
        let to = AIR, n = straight ? 15 : v - 1;
        if (t === s ? shade : has[t] & Has.Shade) {
          to = palette[t][cells[t][e]];
          const m = dim[to];
          if (m) { n = v - m; if (n <= old) continue; }
        }
        if ((flags[from] | flags[to]) & shaped && states.stopsLight(from, to, d)) continue;
        this.put(t, e, shift, n);
        if (n > 1) q.push(t * 4096 + e, n | (d ^ 1) + 1 << 5);
      }
    }
    q.count = 0;
  }
}

/** The `i`th of the 256 cells on side `d` (north, south, west, east). */
function sideCell(d: number, i: number): number {
  switch (d) {
    case 2: return i & 15 | i >> 4 << 8;
    case 3: return i & 15 | 0xf0 | i >> 4 << 8;
    case 4: return i << 4;
    default: return i << 4 | 15;
  }
}

/** Which of the 27 parts of a section a cell is in: 0 at the low edge, 1 inside, 2 at the high edge, per axis. */
const PART = new Uint8Array(4096);
/** Per part, the sections whose drawing looks at it: bit `(dx + 1) + 3 * (dz + 1) + 9 * (dy + 1)`. */
const REACH = new Int32Array(27);
{
  const part = (v: number): number => (v === 0 ? 0 : v === 15 ? 2 : 1);
  for (let c = 0; c < 4096; c++) PART[c] = part(c & 15) + 3 * part(c >> 4 & 15) + 9 * part(c >> 8);
  const seen = (p: number, o: number): boolean => o === 0 || p === o + 1;
  for (let p = 0; p < 27; p++) for (let o = 0; o < 27; o++) {
    if (seen(p % 3, o % 3 - 1) && seen(Math.floor(p / 3) % 3, Math.floor(o / 3) % 3 - 1) && seen(Math.floor(p / 9), Math.floor(o / 9) - 1)) REACH[p] |= 1 << o;
  }
}

/** Collects changed cells and names the sections that must be meshed again: their own and those that border on them. */
export class Touched {
  private bits = new Int32Array(0);
  private list: number[] = [];

  constructor(private readonly store: Store) {}

  mark(section: number, cell: number): void {
    if (section >= this.bits.length) this.bits = new Int32Array(this.store.cells.length);
    if (!this.bits[section]) this.list.push(section);
    this.bits[section] |= 1 << PART[cell];
  }

  /** Calls `each` for every section (some more than once) and forgets them. */
  drain(each: (section: number) => void): void {
    const { next } = this.store;
    for (const s of this.list) {
      let near = 0;
      for (let p = 0, m = this.bits[s]; m; p++, m >>>= 1) if (m & 1) near |= REACH[p];
      this.bits[s] = 0;
      for (let o = 0; near; o++, near >>>= 1) {
        if (!(near & 1)) continue;
        const dx = o % 3 - 1, dz = Math.floor(o / 3) % 3 - 1, dy = Math.floor(o / 9) - 1;
        const h = dy ? next[s * 6 + (dy > 0 ? 1 : 0)] : s;
        if (h < 0) continue;
        const x = dx > 0 ? 5 : 4, z = dz > 0 ? 3 : 2;
        let t = h;
        if (dx && dz) {
          const a = next[h * 6 + x], b = next[h * 6 + z];
          t = a >= 0 ? next[a * 6 + z] : b >= 0 ? next[b * 6 + x] : -1;
        } else if (dx) t = next[h * 6 + x]; else if (dz) t = next[h * 6 + z];
        if (t >= 0) each(t);
      }
    }
    this.list.length = 0;
  }

  /** Forgets everything (a new world). */
  clear(): void { this.bits = new Int32Array(0); this.list.length = 0; }
}
