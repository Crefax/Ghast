/** A section with two cells of its neighbours on every side: all the mesher sees of the world. */
import { StateFlag } from '../shared/data.js';
import { BORDER, P, PAD_CELLS, padIndex, PX, PY, PZ } from './geometry.js';
import { AIR, VOID, Word, type States } from './states.js';
import { FULL_SKY, lightOf, type Store } from './store.js';
import { sectionInRegion } from './vertex.js';

/** Light bytes (sky << 4 | block) as the low bits of a {@link Word}. */
export const LIGHT_WORD = new Uint16Array(256);
for (let l = 0; l < 256; l++) LIGHT_WORD[l] = l & 15 | l >> 4 << 6;

const AIR_CELLS = new Uint8Array(4096), AIR_PALETTE = Uint16Array.of(AIR), VOID_PALETTE = Uint16Array.of(VOID);
/** First pad coordinate, first cell and length of the low neighbour's, the section's own and the high neighbour's part. */
const FROM = [-BORDER, 0, 16], CELL = [16 - BORDER, 0, 0], COUNT = [BORDER, 16, BORDER];

export class Pad {
  readonly states = new Uint16Array(PAD_CELLS);
  /** {@link Word}: the state's bits with the light the game would draw a face in front of that cell with. */
  readonly cell = new Uint32Array(PAD_CELLS);
  /** The section: slot, row and the world position of its corner. */
  slot = 0;
  sy = 0;
  wx = 0; wy = 0; wz = 0;
  /** Number in the region (vertex.ts). */
  section = 0;
  /** Every cell is opaque: only those at the rim can show. */
  solid = false;
  /** Cells with {@link Word.special}, and what is stored there (as a {@link Word}'s light) by pad index. */
  private readonly special = new Int32Array(PAD_CELLS);
  private readonly stored = new Uint16Array(PAD_CELLS);

  constructor(private readonly facts: States) {}

  /** The light stored in a cell, without what its state adds. */
  storedLight(i: number): number { return this.cell[i] & Word.special ? this.stored[i] : this.cell[i] & Word.light; }

  fill(store: Store, s: number): void {
    const { next, rows } = store;
    this.slot = Math.floor(s / rows);
    this.sy = s - this.slot * rows;
    this.wx = store.cx[this.slot] * 16; this.wz = store.cz[this.slot] * 16; this.wy = store.minY + this.sy * 16;
    this.section = sectionInRegion(store.cx[this.slot], this.sy, store.cz[this.slot]);
    this.solid = store.opaque[s] === 4096;
    let special = 0;
    for (let dz = 0; dz < 3; dz++) for (let dx = 0; dx < 3; dx++) {
      const x = dx ? 5 : 4, z = dz ? 3 : 2;
      let side = dx === 1 ? s : next[s * 6 + x];
      if (dz !== 1) {
        if (side >= 0) side = next[side * 6 + z];
        else { const b = next[s * 6 + z]; side = b >= 0 && dx !== 1 ? next[b * 6 + x] : -1; }
      }
      for (let dy = 0; dy < 3; dy++) {
        const t = side < 0 || dy === 1 ? side : next[side * 6 + (dy >> 1)];
        // outside of what is loaded nothing shows; above the world is the sky
        const above = t < 0 && side >= 0 && dy === 2;
        const palette = t >= 0 ? store.palette[t] : above ? AIR_PALETTE : VOID_PALETTE;
        const cells = t >= 0 ? store.cells[t] : AIR_CELLS;
        const light = t >= 0 ? store.light[t] : lightOf(above && store.sky ? FULL_SKY : 0);
        if ((t < 0 || (store.isUniform(t) && !store.ownsLight[t])) && !(this.facts.word[palette[0]] & Word.special)) this.flood(dx, dy, dz, palette[0], light[0]);
        else special = this.copy(dx, dy, dz, palette, cells, light, special);
      }
    }
    if (special) this.relight(special);
  }

  /** One state in one light. */
  private flood(dx: number, dy: number, dz: number, state: number, light: number): void {
    const { states, cell } = this, n = COUNT[dx], w = this.facts.word[state] | LIGHT_WORD[light];
    for (let y = 0; y < COUNT[dy]; y++) for (let z = 0; z < COUNT[dz]; z++) {
      for (let i = padIndex(FROM[dx], FROM[dy] + y, FROM[dz] + z), end = i + n; i < end; i++) { states[i] = state; cell[i] = w; }
    }
  }

  private copy(dx: number, dy: number, dz: number, palette: Uint16Array, cells: Uint8Array | Uint16Array, light: Uint8Array, special: number): number {
    const { states, cell } = this, { word } = this.facts, n = COUNT[dx];
    for (let y = 0; y < COUNT[dy]; y++) for (let z = 0; z < COUNT[dz]; z++) {
      let i = padIndex(FROM[dx], FROM[dy] + y, FROM[dz] + z), c = CELL[dx] | CELL[dz] + z << 4 | CELL[dy] + y << 8;
      for (const end = i + n; i < end; i++, c++) {
        const state = palette[cells[c]], w = word[state];
        states[i] = state;
        cell[i] = w | LIGHT_WORD[light[c]];
        if (w & Word.special) this.special[special++] = i;
      }
    }
    return special;
  }

  /** Cells whose light is not just the stored one: glowing blocks, and before 1.13 those lit by their neighbours. */
  private relight(count: number): void {
    const { cell, facts, stored, special } = this, slabs = facts.rules.slabs === 'cells';
    for (let k = 0; k < count; k++) stored[special[k]] = cell[special[k]] & Word.light;
    for (let k = 0; k < count; k++) {
      const i = special[k];
      let light = this.drawnLight(i);
      if (!light && slabs && i >= PY && facts.isSlab(this.states[i])) light = this.drawnLight(i - PY);
      cell[i] = cell[i] & ~Word.light | light;
    }
  }

  /** What a cell counts for, from the stored light and its state. */
  private drawnLight(i: number): number {
    const { facts } = this, state = this.states[i], flags = facts.flags[state];
    if (flags & StateFlag.Emissive) return 15 | 15 << 6;
    let light = this.storedLight(i);
    if (flags & StateFlag.NeighbourLight) {
      // all six: what a chunk is drawn from looks around that way, the world itself leaves out the one below
      const x = i % P, z = Math.floor(i / PZ) % P, y = Math.floor(i / PY);
      light = 0;
      if (x > 0) light = brighter(light, this.storedLight(i - PX));
      if (x < P - 1) light = brighter(light, this.storedLight(i + PX));
      if (z > 0) light = brighter(light, this.storedLight(i - PZ));
      if (z < P - 1) light = brighter(light, this.storedLight(i + PZ));
      if (y > 0) light = brighter(light, this.storedLight(i - PY));
      if (y < P - 1) light = brighter(light, this.storedLight(i + PY));
    }
    return brighter(light, facts.emission[state]);
  }
}

/** The higher level of each kind of two lights (as in a {@link Word}). */
export function brighter(a: number, b: number): number { return Math.max(a & 63, b & 63) | Math.max(a & 63 << 6, b & 63 << 6); }
