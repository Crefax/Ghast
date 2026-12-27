/** Biome colours of grass, leaves and water, blended over the blocks around as the game does. */
import type { Biome } from '../shared/data.js';
import { Simplex } from './noise.js';
import { Tint } from './states.js';
import type { Store } from './store.js';

const SWAMP = 1, DARK_FOREST = 2;
/** Where the swamp's grass is dark, and how warm a place is (before 1.13). */
const swampNoise = new Simplex(2345), warmthNoise = new Simplex(1234);

/** The colours of every biome, by numeric id. */
export class BiomeColors {
  /** Four tables in the order of the {@link Tint} codes: grass, foliage, dry foliage, water. */
  private readonly tables: Uint32Array[];
  private readonly modifier: Uint8Array;
  private readonly temperature: Float64Array;
  private readonly downfall: Float64Array;
  /** Bit per kind: the colour comes from the colour map. */
  private readonly mapped: Uint8Array;

  /**
   * `list`: biomes by numeric id (gaps allowed). `maps`: the `colormaps` file. `byHeight`: it gets colder above y 64,
   * and the colours from the map with it (the legacy family).
   */
  constructor(list: ReadonlyArray<Biome | null | undefined>, private readonly maps: Uint8Array, readonly byHeight = false) {
    const n = Math.max(1, list.length);
    this.tables = [0, 1, 2, 3].map(() => new Uint32Array(n));
    this.modifier = new Uint8Array(n);
    this.mapped = new Uint8Array(n);
    this.temperature = new Float64Array(n);
    this.downfall = new Float64Array(n);
    const plains = list.find(b => b?.name === 'plains') ?? { name: '', temperature: 0.8, downfall: 0.4, water: 0xffffff };
    for (let i = 0; i < n; i++) {
      const b = list[i] ?? plains;
      this.temperature[i] = b.temperature;
      this.downfall[i] = b.downfall;
      [b.grass, b.foliage, b.dryFoliage, b.water].forEach((c, kind) => {
        if (c === undefined) this.mapped[i] |= 1 << kind;
        this.tables[kind][i] = c ?? this.fromMap(kind, b.temperature, b.downfall);
      });
      this.modifier[i] = b.grassModifier === 'swamp' ? SWAMP : b.grassModifier === 'dark_forest' ? DARK_FOREST : 0;
    }
  }

  private fromMap(kind: number, temperature: number, downfall: number): number {
    const t = Math.max(0, Math.min(1, temperature)), d = Math.max(0, Math.min(1, downfall)) * t;
    const o = (kind * 65536 + Math.floor((1 - t) * 255) + Math.floor((1 - d) * 255) * 256) * 3, { maps } = this;
    return o + 2 < maps.length ? maps[o] << 16 | maps[o + 1] << 8 | maps[o + 2] : 0xffffff;
  }

  /** The colour is the same everywhere in the biome (at one height). */
  isEven(kind: number, biome: number): boolean { return kind !== 0 || this.modifier[biome] !== SWAMP; }

  /** Unblended colour of a block at x, z; `kind` counts from {@link Tint.grass}, `colder` is taken off the temperature. */
  at(kind: number, biome: number, x: number, z: number, colder = 0): number {
    const i = biome < this.modifier.length ? biome : 0, m = kind === 0 ? this.modifier[i] : 0;
    if (m === SWAMP) return swampNoise.at(x * 0.0225, z * 0.0225) < -0.1 ? 0x4c763c : 0x6a7039;
    const c = colder && this.mapped[i] >> kind & 1 ? this.fromMap(kind, this.temperature[i] - colder, this.downfall[i]) : this.tables[kind][i];
    return m ? ((c & 0xfefefe) + 0x28340a) >> 1 : c;
  }
}

/**
 * The biomes by numeric id. `own`: the version's; `registry`: `WorldInfo.biomes`, whose place is the id and whose
 * `data` goes before the client's own entry of that name. Without one the ids are the version's fixed ones.
 */
export function biomesById(own: ReadonlyArray<Biome>, registry?: ReadonlyArray<{ name: string; data?: Record<string, unknown> } | null>): Array<Biome | null> {
  const plain = (name: string): string => name.replace(/^minecraft:/, '');
  if (registry) return registry.map(r => (!r ? null : r.data ? fromRegistry(plain(r.name), r.data) : own.find(b => b.name === plain(r.name)) ?? null));
  const out: Array<Biome | null> = [];
  for (const b of own) if (b.id !== undefined) out[b.id] = b;
  return Array.from(out, b => b ?? null);
}

/** A biome as a server describes it: numbers, with the colours in `effects`, as numbers or `#rrggbb`. */
function fromRegistry(name: string, data: Record<string, unknown>): Biome {
  const effects = (data.effects ?? {}) as Record<string, unknown>, modifier = effects.grass_color_modifier;
  const color = (v: unknown): number | undefined => (typeof v === 'number' ? v & 0xffffff : typeof v === 'string' && /^#[0-9a-f]{6}$/i.test(v) ? parseInt(v.slice(1), 16) : undefined);
  return {
    name, temperature: Number(data.temperature ?? 0.8), downfall: Number(data.downfall ?? 0.4), grass: color(effects.grass_color), foliage: color(effects.foliage_color),
    dryFoliage: color(effects.dry_foliage_color), water: color(effects.water_color) ?? 0x3f76e4, ...(modifier === 'swamp' || modifier === 'dark_forest' ? { grassModifier: modifier } : {}),
  };
}

/** Tint of the blocks of one section at a time. */
export class Tints {
  /** Blocks to each side that are mixed in, 0..7. */
  private radius = 1;
  private slot = -1;
  private readonly around = new Int32Array(9);
  private base = 0;
  /** Blended 16 x 16 layers by kind and height; `free` holds the arrays between sections. */
  private readonly layers = new Map<number, Uint32Array>();
  private readonly free: Uint32Array[] = [];
  private lastKey = -1;
  private last: Uint32Array = new Uint32Array(256);
  /** The warmth of the places around the column, once it is needed. */
  private readonly warmth = new Float32Array(30 * 30);
  private hasWarmth = false;
  /** Where borders are blurred: {@link Store.oneAround} of the cells the layer lies in, nine to a side, and the level they are of. */
  private readonly even = new Int32Array(81);
  private evenLevel = NaN;
  /** By level + 1 (from the bottom of the world): 0 not known, 1 no border runs through the layers in it, 2 one does. */
  private readonly borders = new Uint8Array(1026);

  constructor(private readonly store: Store, private colors: BiomeColors) {}

  setColors(colors: BiomeColors): void { this.colors = colors; this.forget(); }
  setRadius(radius: number): void { this.radius = Math.max(0, Math.min(7, radius)); this.forget(); }

  /** Drops the blended layers: a column came or went, or the settings changed. */
  forget(): void {
    for (const l of this.layers.values()) this.free.push(l);
    this.layers.clear();
    this.lastKey = this.slot = -1;
    this.hasWarmth = false;
    this.evenLevel = NaN;
    this.borders.fill(0);
  }

  /** Before the section's blocks are asked for. */
  begin(slot: number, sy: number): void {
    const { store } = this;
    this.base = sy * 16;
    if (slot !== this.slot) {
      this.forget();
      this.slot = slot;
      for (let i = 0; i < 9; i++) this.around[i] = i === 4 ? slot : store.column(store.cx[slot] + i % 3 - 1, store.cz[slot] + Math.floor(i / 3) - 1);
    }
  }

  /** `code` is one of {@link Tint}; the position in the section. */
  color(code: number, x: number, y: number, z: number): number {
    const kind = code === Tint.grassBelow ? 0 : code - Tint.grass, { store, slot } = this;
    const h = this.level(kind, this.base + y - (code === Tint.grassBelow ? 1 : 0)), key = kind + 4 * (h + 4);
    if (key !== this.lastKey) {
      let l = this.layers.get(key);
      if (!l) { l = this.free.pop() ?? new Uint32Array(256); this.blend(l, kind, h, store.cx[slot] * 16, store.cz[slot] * 16); this.layers.set(key, l); }
      this.last = l;
      this.lastKey = key;
    }
    return this.last[x | z << 4];
  }

  /** The height that stands for all with the same biomes and warmth: they share a layer. */
  private level(kind: number, h: number): number {
    const { store, slot } = this, cold = 65 - store.minY;
    if (store.biomes2d[slot]) return this.colors.byHeight && kind < 2 && h >= cold ? h : 0;
    const cells = store.biomes3d[slot * store.rows + (Math.max(0, h) >> 4)];
    if (typeof cells !== 'number' && cells.length !== 64) return h;
    if (!store.zoom) return h & ~3;
    if (store.zoom.flat) return 0;
    // blurred borders lie elsewhere at every height; where there are none, the four heights of a level are the same
    const level = h - 2 >> 2;
    if (!this.borders[level + 1]) this.borders[level + 1] = this.measureEven(h) ? 1 : 2;
    return this.borders[level + 1] === 1 ? level * 4 + 2 : h;
  }

  /** Fills {@link even} for a height; true when none of the layer's blocks is near a border or a column that is not there. */
  private measureEven(h: number): boolean {
    const { store, slot, even, radius: r } = this, level = store.zoom!.level(h + store.minY);
    if (level !== this.evenLevel) {
      this.evenLevel = level;
      const x = store.cx[slot] * 4 + (-r - 2 >> 2), z = store.cz[slot] * 4 + (-r - 2 >> 2);
      for (let i = 0; i < 81; i++) even[i] = store.oneAround(x + i % 9, level, z + Math.floor(i / 9));
    }
    const side = (13 + r >> 2) - (-r - 2 >> 2);
    for (let i = 0; i <= side; i++) for (let k = 0; k <= side; k++) if (even[k + 9 * i] < 0) return false;
    return true;
  }

  private blend(out: Uint32Array, kind: number, h: number, wx: number, wz: number): void {
    const { store, colors, around, radius: r, slot } = this, n = 16 + 2 * r;
    const one = this.single(h);
    if (one >= 0 && colors.isEven(kind, one)) { out.fill(colors.at(kind, one, 0, 0)); return; }
    const zooms = store.zooms(slot), above = colors.byHeight ? h + store.minY - 64 : 0;
    if (above > 0) this.measureWarmth(n, wx - r, wz - r);
    if (zooms) this.measureEven(h);
    const from = -r - 2 >> 2;
    for (let z = -r; z < 16 + r; z++) for (let x = -r; x < 16 + r; x++) {
      const other = around[(x >> 4) + 1 + 3 * ((z >> 4) + 1)], i = (x + r) + n * (z + r);
      let b: number;
      if (other < 0) b = store.biome(slot, Math.max(0, Math.min(15, x)), h, Math.max(0, Math.min(15, z)));
      else if (!zooms) b = store.biome(other, x & 15, h, z & 15);
      else if ((b = this.even[(x - 2 >> 2) - from + 9 * ((z - 2 >> 2) - from)]) < 0) b = store.blurred(other, wx + x, h, wz + z);
      raw[i] = colors.at(kind, b, wx + x, wz + z, above > 0 ? (this.warmth[i] + above) / 600 : 0);
    }
    if (!r) { for (let i = 0; i < 256; i++) out[i] = raw[i]; return; }
    // sums over the square: along x, then along z, one channel at a time
    const side = 2 * r + 1, count = side * side;
    out.fill(0);
    for (let shift = 0; shift < 24; shift += 8) {
      for (let z = 0; z < n; z++) {
        let sum = 0;
        for (let x = 0; x < side; x++) sum += raw[x + n * z] >> shift & 255;
        for (let x = 0; ; x++) {
          rows[x + 16 * z] = sum;
          if (x === 15) break;
          sum += (raw[x + side + n * z] >> shift & 255) - (raw[x + n * z] >> shift & 255);
        }
      }
      for (let x = 0; x < 16; x++) {
        let sum = 0;
        for (let z = 0; z < side; z++) sum += rows[x + 16 * z];
        for (let z = 0; ; z++) {
          out[x | z << 4] |= Math.floor(sum / count) << shift;
          if (z === 15) break;
          sum += rows[x + 16 * (z + side)] - rows[x + 16 * z];
        }
      }
    }
  }

  private measureWarmth(n: number, wx: number, wz: number): void {
    if (this.hasWarmth) return;
    this.hasWarmth = true;
    for (let z = 0; z < n; z++) for (let x = 0; x < n; x++) this.warmth[x + n * z] = warmthNoise.at((wx + x) / 8, (wz + z) / 8) * 4;
  }

  /** The one biome of this and the eight sections around it at a height, or -1. */
  private single(h: number): number {
    const { store, around } = this, row = (y: number): number => Math.max(0, Math.min(store.rows - 1, y >> 4));
    // a blurred border may take the cell above or below
    const low = store.zoom ? row(h - 2) : row(h), high = store.zoom ? row(h + 5) : low;
    let one = -1;
    for (let i = 0; i < 9; i++) for (let sy = low; sy <= high && around[i] >= 0; sy++) {
      const b = store.biomes2d[around[i]] ? null : store.biomes3d[around[i] * store.rows + sy];
      if (typeof b !== 'number' || (one >= 0 && b !== one)) return -1;
      one = b;
    }
    return one;
  }
}

const raw = new Int32Array(30 * 30), rows = new Int32Array(16 * 30);
