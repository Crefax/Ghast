/**
 * The columns the worker holds, in flat arrays.
 *
 * Columns lie in a square grid of slots (`size` a power of two, the slot from the low bits of cx and cz), so no
 * lookup needs a string or a hash. Section `s = slot * rows + sy`, with `sy` counted from the bottom of the world.
 * Every section of a loaded column exists, also one of nothing but air: it has light. Arrays that hold one value
 * everywhere are shared and copied on the first write.
 */
import { StateFlag } from '../shared/data.js';
import type { Tile } from '../shared/protocol2.js';
import { AIR, Kind, type States } from './states.js';
import { BiomeZoom } from './zoom.js';

/** A section as the wire decoder hands it over; the arrays change hands. */
export interface SectionData {
  /** Server states. */
  palette: ArrayLike<number>;
  /** Per cell (`x | z << 4 | y << 8`) an index into the palette; null: the whole section is `palette[0]`. */
  cells: Uint8Array | Uint16Array | null;
}

export interface ColumnData {
  cx: number;
  cz: number;
  /** From the bottom row up; null or missing: air. */
  sections: ReadonlyArray<SectionData | null>;
  /**
   * Numeric biome ids. `column`: 256 of them (`x | z << 4`), before 1.15. `cells`: per section either one id, 64
   * (cells of 4 blocks, `x | z << 2 | y << 4`) or 4096 (one per block).
   */
  biomes: { kind: 'column'; ids: ArrayLike<number> } | { kind: 'cells'; sections: ReadonlyArray<number | ArrayLike<number>> };
  /** Block entities at world positions. */
  tiles?: Tile[];
}

/** Bits of {@link Store.has}: what occurs in a section (or did before an edit). */
export const Has = {
  /** Something to draw. */
  Drawn: 1,
  /** A cell that dims or shapes light; without it light needs no look at the states. */
  Shade: 2,
  Glow: 4,
  /** A cell that stops rain. */
  Cover: 8,
} as const;

/** The world outside the sections: its bottom row, height and sky. */
export interface Dimension {
  minY: number;
  rows: number;
  sky: boolean;
  /** `WorldInfo.zoomSeed`: biomes in cells of four blocks have blurred borders. */
  zoomSeed?: string;
  /** The borders are the same at every height (the overworld of 1.16.5). */
  zoomFlat?: boolean;
}

/** The grid grows up to this many columns per side. */
const MAX_SIZE = 128;
const UNIFORM = new Uint8Array(4096);
/** One array per light value, made when first needed. Never written. */
const uniformLight: Uint8Array[] = [];
export const lightOf = (value: number): Uint8Array => (uniformLight[value] ??= new Uint8Array(4096).fill(value));
export const FULL_SKY = 15 << 4;

export class Store {
  minY = 0;
  rows = 16;
  sky = true;
  /** Columns per side of the grid. */
  size = 0;
  columns = 0;

  // by slot
  cx = new Int32Array(0);
  cz = new Int32Array(0);
  loaded = new Uint8Array(0);
  /** World y of the first cell above everything that stops rain, 256 per slot. */
  top = new Int16Array(0);
  tiles: Array<Map<number, Tile> | null> = [];
  /** Blurs the borders of biomes that come in cells; null: the cells as they are. */
  zoom: BiomeZoom | null = null;
  biomes2d: Array<ArrayLike<number> | null> = [];

  // by section
  cells: Array<Uint8Array | Uint16Array> = [];
  /** Page states; more room than {@link paletteSize} entries. */
  palette: Uint16Array[] = [];
  paletteSize = new Uint16Array(0);
  light: Uint8Array[] = [];
  /** The section's light array is its own and may be written. */
  ownsLight = new Uint8Array(0);
  biomes3d: Array<ArrayLike<number> | number> = [];
  /** Opaque cells. */
  opaque = new Uint16Array(0);
  has = new Uint8Array(0);
  /** Pairs of sides that see each other (connectivity.ts). */
  links = new Uint16Array(0);
  /** Section index in every direction, -1 where there is none: six per section. */
  next = new Int32Array(0);

  constructor(readonly states: States) {}

  /** Forgets every column. `view`: columns around the bot in each direction. */
  configure(d: Dimension, view: number): void {
    this.minY = d.minY; this.rows = d.rows; this.sky = d.sky;
    this.zoom = d.zoomSeed !== undefined ? new BiomeZoom(d.zoomSeed, !!d.zoomFlat) : null;
    let size = 4;
    while (size < view * 2 + 3) size *= 2;
    this.allocate(size);
    this.columns = 0;
  }

  private allocate(size: number): void {
    const slots = size * size, n = slots * this.rows;
    this.size = size;
    this.cx = new Int32Array(slots); this.cz = new Int32Array(slots); this.loaded = new Uint8Array(slots);
    this.top = new Int16Array(slots * 256);
    this.tiles = new Array(slots).fill(null); this.biomes2d = new Array(slots).fill(null);
    this.cells = new Array(n).fill(UNIFORM); this.palette = new Array(n).fill(NO_PALETTE);
    this.paletteSize = new Uint16Array(n);
    this.light = new Array(n).fill(lightOf(0)); this.ownsLight = new Uint8Array(n);
    this.biomes3d = new Array(n).fill(0);
    this.opaque = new Uint16Array(n); this.has = new Uint8Array(n); this.links = new Uint16Array(n);
    this.next = new Int32Array(n * 6).fill(-1);
  }

  /** Twice the grid, when two columns want the same slot. Section numbers change: {@link onRenumber} says how. */
  private grow(): void {
    const old = { ...this } as Store, oldSlots = old.size * old.size;
    this.allocate(old.size * 2);
    const moved = new Int32Array(oldSlots).fill(-1);
    for (let from = 0; from < oldSlots; from++) if (old.loaded[from]) {
      const to = this.slot(old.cx[from], old.cz[from]);
      moved[from] = to;
      this.cx[to] = old.cx[from]; this.cz[to] = old.cz[from]; this.loaded[to] = 1;
      this.top.set(old.top.subarray(from * 256, from * 256 + 256), to * 256);
      this.tiles[to] = old.tiles[from]; this.biomes2d[to] = old.biomes2d[from];
      for (let sy = 0; sy < this.rows; sy++) {
        const a = from * this.rows + sy, b = to * this.rows + sy;
        this.cells[b] = old.cells[a]; this.palette[b] = old.palette[a]; this.paletteSize[b] = old.paletteSize[a];
        this.light[b] = old.light[a]; this.ownsLight[b] = old.ownsLight[a]; this.biomes3d[b] = old.biomes3d[a];
        this.opaque[b] = old.opaque[a]; this.has[b] = old.has[a]; this.links[b] = old.links[a];
      }
    }
    for (let slot = 0; slot < this.loaded.length; slot++) if (this.loaded[slot]) this.link(slot, true);
    this.onRenumber?.(moved);
  }

  /** Called after the grid grew, with the new slot of every old one (-1: was empty). */
  onRenumber: ((moved: Int32Array) => void) | null = null;
  /** Called when a column had to go because another one, more than {@link MAX_SIZE} away, came to its slot. */
  onEvict: ((cx: number, cz: number) => void) | null = null;

  private slot(cx: number, cz: number): number { return (cx & this.size - 1) + this.size * (cz & this.size - 1); }

  /** The slot of a loaded column, or -1. */
  column(cx: number, cz: number): number {
    const s = this.slot(cx, cz);
    return this.loaded[s] && this.cx[s] === cx && this.cz[s] === cz ? s : -1;
  }

  /** The section that holds a block, or -1. */
  section(x: number, y: number, z: number): number {
    const sy = y - this.minY >> 4;
    if (sy < 0 || sy >= this.rows) return -1;
    const slot = this.column(x >> 4, z >> 4);
    return slot < 0 ? -1 : slot * this.rows + sy;
  }

  /** Page state of a block; `outside` where nothing is loaded, air above and below the world. */
  state(x: number, y: number, z: number, outside: number = AIR): number {
    const s = this.section(x, y, z);
    if (s < 0) return this.column(x >> 4, z >> 4) < 0 ? outside : AIR;
    return this.palette[s][this.cells[s][cellOf(x, y - this.minY, z)]];
  }

  /** Light of a block as sky << 4 | block: open sky above the world and where nothing is loaded. */
  lightAt(x: number, y: number, z: number): number {
    const s = this.section(x, y, z);
    if (s >= 0) return this.light[s][cellOf(x, y - this.minY, z)];
    return this.sky && (y >= this.minY || this.column(x >> 4, z >> 4) < 0) ? FULL_SKY : 0;
  }

  /** Puts a column in, over the one that was there; its light is dark until the light engine has been over it. */
  load(data: ColumnData): number {
    while (this.loaded[this.slot(data.cx, data.cz)] && this.column(data.cx, data.cz) < 0) {
      if (this.size < MAX_SIZE) { this.grow(); continue; }
      // so far apart that one of them must be a leftover
      const slot = this.slot(data.cx, data.cz), cx = this.cx[slot], cz = this.cz[slot];
      this.unload(cx, cz);
      this.onEvict?.(cx, cz);
    }
    const slot = this.slot(data.cx, data.cz), { rows, states } = this;
    if (!this.loaded[slot]) {
      this.loaded[slot] = 1;
      this.columns++;
      this.cx[slot] = data.cx; this.cz[slot] = data.cz;
      this.link(slot, true);
    }
    for (let sy = 0; sy < rows; sy++) {
      const s = slot * rows + sy, d = data.sections[sy];
      const n = d ? d.palette.length : 1;
      const palette = new Uint16Array(n + 4);
      for (let i = 0; i < n; i++) palette[i] = d ? states.id(d.palette[i]) : AIR;
      this.palette[s] = palette;
      this.paletteSize[s] = n;
      this.cells[s] = d?.cells ?? UNIFORM;
      this.light[s] = lightOf(0);
      this.ownsLight[s] = 0;
      this.summarise(s);
    }
    this.setBiomes(slot, data.biomes);
    this.tiles[slot] = data.tiles?.length ? new Map(data.tiles.map(t => [this.tileKey(t.x, t.y, t.z), t])) : null;
    this.rainHeights(slot);
    return slot;
  }

  /** Takes a column out; false when it was not there. */
  unload(cx: number, cz: number): boolean {
    const slot = this.column(cx, cz);
    if (slot < 0) return false;
    this.link(slot, false);
    this.loaded[slot] = 0;
    this.columns--;
    this.tiles[slot] = this.biomes2d[slot] = null;
    for (let s = slot * this.rows, end = s + this.rows; s < end; s++) {
      this.cells[s] = UNIFORM; this.palette[s] = NO_PALETTE; this.paletteSize[s] = 0;
      this.light[s] = lightOf(0); this.ownsLight[s] = 0; this.biomes3d[s] = 0;
      this.opaque[s] = this.has[s] = this.links[s] = 0;
    }
    return true;
  }

  /** Sets the entries of {@link next} between a column and its neighbours, both ways. */
  private link(slot: number, on: boolean): void {
    const { rows, next } = this;
    for (let sy = 0; sy < rows; sy++) {
      const s = slot * rows + sy;
      next[s * 6] = on && sy > 0 ? s - 1 : -1;
      next[s * 6 + 1] = on && sy < rows - 1 ? s + 1 : -1;
    }
    for (let d = 2; d < 6; d++) {
      const other = this.column(this.cx[slot] + (d === 4 ? -1 : d === 5 ? 1 : 0), this.cz[slot] + (d === 2 ? -1 : d === 3 ? 1 : 0));
      for (let sy = 0; sy < rows; sy++) {
        next[(slot * rows + sy) * 6 + d] = on && other >= 0 ? other * rows + sy : -1;
        if (other >= 0) next[(other * rows + sy) * 6 + (d ^ 1)] = on ? slot * rows + sy : -1;
      }
    }
  }

  /** Counts the opaque cells and notes what occurs. */
  private summarise(s: number): void {
    const { palette, cells, states } = this, p = palette[s], c = cells[s], n = this.paletteSize[s];
    let has = 0, solid = 0;
    for (let i = 0; i < n; i++) {
      has |= hasOf(states, p[i]);
      if (states.flags[p[i]] & StateFlag.Opaque) solid++;
    }
    this.has[s] = has;
    if (solid === n) this.opaque[s] = 4096;
    else if (!solid) this.opaque[s] = 0;
    else {
      const flags = states.flags;
      let count = 0;
      for (let i = 0; i < 4096; i++) count += flags[p[c[i]]] >> 1 & 1;
      this.opaque[s] = count;
    }
  }

  /** Changes one cell; returns the page state it had. */
  set(s: number, cell: number, state: number): number {
    let cells = this.cells[s], p = this.palette[s];
    const before = p[cells[cell]];
    if (before === state) return before;
    let n = this.paletteSize[s], i = 0;
    while (i < n && p[i] !== state) i++;
    if (i === n) {
      if (n === p.length) { this.palette[s] = new Uint16Array(n * 2); this.palette[s].set(p); p = this.palette[s]; }
      p[n++] = state;
      this.paletteSize[s] = n;
    }
    if (i > 255 && cells instanceof Uint8Array) cells = this.cells[s] = Uint16Array.from(cells);
    else if (cells === UNIFORM) cells = this.cells[s] = new Uint8Array(4096);
    cells[cell] = i;
    this.has[s] |= hasOf(this.states, state);
    this.opaque[s] += (this.states.flags[state] >> 1 & 1) - (this.states.flags[before] >> 1 & 1);
    return before;
  }

  /** The section's light array, made its own. */
  writableLight(s: number): Uint8Array {
    if (this.ownsLight[s]) return this.light[s];
    this.ownsLight[s] = 1;
    return (this.light[s] = this.light[s].slice());
  }

  setUniformLight(s: number, value: number): void { this.light[s] = lightOf(value); this.ownsLight[s] = 0; }

  isUniform(s: number): boolean { return this.cells[s] === UNIFORM; }

  // ---- block entities --------------------------------------------------------------------------------------

  private tileKey(x: number, y: number, z: number): number { return x & 15 | (z & 15) << 4 | (y - this.minY) << 8; }

  tile(x: number, y: number, z: number): Tile['data'] | undefined {
    const slot = this.column(x >> 4, z >> 4);
    return slot < 0 ? undefined : this.tiles[slot]?.get(this.tileKey(x, y, z))?.data;
  }

  /** Sets or (null) removes the data of a block entity. Returns whether anything changed. */
  setTile(x: number, y: number, z: number, data: Tile['data'] | null): boolean {
    const slot = this.column(x >> 4, z >> 4);
    if (slot < 0) return false;
    const key = this.tileKey(x, y, z);
    if (!data) return this.tiles[slot]?.delete(key) ?? false;
    (this.tiles[slot] ??= new Map()).set(key, { x, y, z, data });
    return true;
  }

  // ---- biomes and rain --------------------------------------------------------------------------------------

  /** Whether a column has these biomes. */
  hasBiomes(slot: number, biomes: ColumnData['biomes']): boolean {
    type Ids = ArrayLike<number> | number | null;
    const same = (a: Ids, b: Ids): boolean => {
      if (a === b) return true;
      if (a === null || b === null || typeof a === 'number' || typeof b === 'number' || a.length !== b.length) return false;
      for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return false;
      return true;
    };
    if (biomes.kind === 'column') return same(this.biomes2d[slot], biomes.ids);
    if (this.biomes2d[slot]) return false;
    for (let sy = 0; sy < this.rows; sy++) if (!same(this.biomes3d[slot * this.rows + sy], biomes.sections[sy] ?? 0)) return false;
    return true;
  }

  /** Puts new biomes over a column's. */
  setBiomes(slot: number, biomes: ColumnData['biomes']): void {
    this.biomes2d[slot] = biomes.kind === 'column' ? biomes.ids : null;
    for (let sy = 0; sy < this.rows; sy++) this.biomes3d[slot * this.rows + sy] = biomes.kind === 'cells' ? biomes.sections[sy] ?? 0 : 0;
  }

  /** The biomes of a column are cells with blurred borders. */
  zooms(slot: number): boolean { return this.zoom !== null && !this.biomes2d[slot]; }

  /**
   * Numeric biome of a block (world position), blurred borders included. `y` counts from the bottom of the world.
   * -1 where nothing is loaded.
   */
  biomeAt(x: number, y: number, z: number): number {
    const slot = this.column(x >> 4, z >> 4);
    if (slot < 0) return -1;
    const s = slot * this.rows + (Math.max(0, Math.min(this.rows * 16 - 1, y)) >> 4), cells = this.biomes3d[s];
    if (!this.zooms(slot) || (typeof cells !== 'number' && cells.length !== 64)) return this.biome(slot, x & 15, y, z & 15);
    const one = this.oneAround(x - 2 >> 2, this.zoom!.level(y + this.minY), z - 2 >> 2);
    return one >= 0 ? one : this.blurred(slot, x, y, z);
  }

  /** {@link biomeAt} for a block of the column `slot` that is near a border. */
  blurred(slot: number, x: number, y: number, z: number): number {
    const zoom = this.zoom!;
    zoom.find(x, y + this.minY, z);
    const other = this.column(zoom.x >> 2, zoom.z >> 2);
    // (a cell of a column that is not there: the block's own)
    return other < 0 ? this.biome(slot, x & 15, y, z & 15) : this.biome(other, zoom.x << 2 & 15, (zoom.y << 2) - this.minY, zoom.z << 2 & 15);
  }

  /**
   * The biome of a block that belongs to one of the eight cells (four blocks wide, world position) from this one up,
   * when they all have the same: most of a world is far from a border. -1 when they differ or one is not loaded.
   */
  oneAround(cx: number, cy: number, cz: number): number {
    const one = this.cellBiome(cx, cy, cz);
    for (let i = 1; i < 8 && one >= 0; i++) if (this.cellBiome(cx + (i >> 2), cy + (i >> 1 & 1), cz + (i & 1)) !== one) return -1;
    return one;
  }

  private cellBiome(cx: number, cy: number, cz: number): number {
    const slot = this.column(cx >> 2, cz >> 2);
    return slot < 0 ? -1 : this.biome(slot, cx << 2 & 15, (cy << 2) - this.minY, cz << 2 & 15);
  }

  /** Numeric biome of a cell of a loaded column; `y` counts from the bottom of the world and is clamped to it. */
  biome(slot: number, x: number, y: number, z: number): number {
    const flat = this.biomes2d[slot];
    if (flat) return flat[x | z << 4];
    const h = Math.max(0, Math.min(this.rows * 16 - 1, y)), b = this.biomes3d[slot * this.rows + (h >> 4)];
    if (typeof b === 'number') return b;
    return b.length === 64 ? b[x >> 2 | z >> 2 << 2 | (h >> 2 & 3) << 4] : b[x | z << 4 | (h & 15) << 8];
  }

  /** Fills {@link top} for a column. */
  private rainHeights(slot: number): void {
    const { rows, minY, states } = this, at = slot * 256;
    this.top.fill(minY, at, at + 256);
    let left = 256;
    for (let sy = rows - 1; sy >= 0 && left; sy--) {
      const s = slot * rows + sy;
      if (!(this.has[s] & Has.Cover)) continue;
      const p = this.palette[s], c = this.cells[s];
      for (let i = 4095; i >= 0; i--) {
        if (this.top[at + (i & 255)] === minY && states.flags[p[c[i]]] & StateFlag.StopsRain) { this.top[at + (i & 255)] = minY + sy * 16 + (i >> 8) + 1; left--; }
      }
    }
  }

  /** After a change of one block; returns whether the height of its column moved. */
  updateTop(slot: number, x: number, y: number, z: number): boolean {
    const at = slot * 256 + (x & 15 | (z & 15) << 4), before = this.top[at], { states, minY, rows } = this;
    if (y + 1 < before) return false;
    const covers = (h: number): boolean => {
      const s = slot * rows + (h - minY >> 4);
      return (states.flags[this.palette[s][this.cells[s][cellOf(x, h - minY, z)]]] & StateFlag.StopsRain) !== 0;
    };
    let h = y;
    while (h >= minY && !covers(h)) h--;
    this.top[at] = h + 1;
    return h + 1 !== before;
  }
}

const NO_PALETTE = new Uint16Array(4);

/** Cell index; `y` from the bottom of the world. */
export const cellOf = (x: number, y: number, z: number): number => x & 15 | (z & 15) << 4 | (y & 15) << 8;

function hasOf(states: States, state: number): number {
  const f = states.flags[state];
  return (states.kind[state] & (Kind.Model | Kind.Fluid | Kind.Entity) ? Has.Drawn : 0)
    | (states.dimBlock[state] !== 1 || states.dimSky[state] !== 0 || f & StateFlag.ShapeLight ? Has.Shade : 0)
    | (states.emission[state] ? Has.Glow : 0) | (f & StateFlag.StopsRain ? Has.Cover : 0);
}
