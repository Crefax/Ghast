/**
 * What the sky, the air and the light of a world depend on for as long as the bot is in it: its dimension type and the
 * looks of its biomes. Made once from WORLD (shared/protocol2.ts) and the version's biomes file; render/env.ts asks it
 * for every picture. Pure.
 */
import type { VersionProfile } from '../profile.js';
import type { Biome } from '../shared/data.js';
import type { WorldInfo } from '../shared/protocol2.js';
import { Simplex } from '../world/noise.js';
import { AttributeLayers, channels, color, overworldTimelines, readChanges, readTimeline, type Around, type Changes, type Timeline } from './attributes.js';

export type Rgb = [number, number, number];

/** `overworld`: sun, moon and stars over a coloured disc; `end`: the dark tiles; `none`: only the fog. */
export type SkyKind = 'overworld' | 'end' | 'none';

/** What the page knows of a dimension; all of it is in {@link WorldInfo}. `flat`: a superflat world, whose void is not dark (absent: nobody said). */
export interface Dimension extends Pick<WorldInfo, 'type' | 'typeData' | 'minY' | 'hasSkyLight' | 'hasCeiling' | 'ambientLight' | 'seaLevel'> { flat?: boolean }

/** The climate and, before 26, the colours of a biome. */
export interface BiomeLook { temperature: number; rains: boolean; swamp: boolean; sky: Rgb; fog: Rgb; waterFog: Rgb }

export const OVERWORLD: Dimension = { type: 'minecraft:overworld', minY: 0, hasSkyLight: true, hasCeiling: false, ambientLight: 0, seaLevel: 63 };
/** No ordinary ground is this close to the bottom of its world, blocks. */
const LOW = 32;
const PLAINS: BiomeLook = { temperature: 0.8, rains: true, swamp: false, sky: rgb(0x78a7ff), fog: rgb(0xc0d8ff), waterFog: rgb(0x050533) };

function rgb(c: number): Rgb { return channels(c, 3) as Rgb; }

/** Attributes of the game's own dimension types, for a server that only names one. */
const OWN_TYPES: Record<string, Record<string, unknown>> = {
  overworld: { ambient_light_color: '#0a0a0a', cloud_color: '#ccffffff', cloud_height: 192.33, fog_color: '#c0d8ff', sky_color: '#78a7ff' },
  the_nether: { ambient_light_color: '#302821', fog_start_distance: 10, fog_end_distance: 96, sky_light_color: '#7a7aff', sky_light_factor: 0, sky_light_level: 4 },
  the_end: { ambient_light_color: '#3f473f', fog_color: '#181318', sky_color: '#000000', sky_light_color: '#ac60cd', sky_light_factor: 0 },
};
OWN_TYPES.overworld_caves = OWN_TYPES.overworld;

const plain = (name: string): string => name.replace(/^#?minecraft:/, '');
const isObject = (v: unknown): v is Record<string, unknown> => typeof v === 'object' && v !== null && !Array.isArray(v);

/** Gives the lie of the land its cold and warm spots (the game's noise over the temperature). */
const spots = new Simplex(1234);

/** The temperature at a height: it gets colder above the snow line, a little sooner in some places than in others. */
export function temperatureAt(temperature: number, x: number, y: number, z: number, modern: boolean, seaLevel = 63): number {
  const line = modern ? seaLevel + 17 : 64;
  if (y <= line) return temperature;
  return temperature - (spots.at(x / 8, z / 8) * (modern ? 8 : 4) + y - line) * (modern ? 0.05 / 40 : 0.05 / 30);
}

/** The sky colour the versions before 1.16 have for a temperature: a blue, deeper where it is cold. */
export function warmSky(temperature: number, out: Rgb): Rgb {
  const t = Math.max(-1, Math.min(1, temperature / 3)), hue = (0.62222224 - t * 0.05) * 6, saturation = 0.5 + t * 0.1, sector = Math.floor(hue), part = hue - sector;
  const low = 1 - saturation, down = 1 - saturation * part, up = 1 - saturation * (1 - part);
  // (the hue lies between cyan and violet: sectors 3 and 4 of 6)
  if (sector === 3) { out[0] = low; out[1] = down; } else { out[0] = up; out[1] = low; }
  out[2] = 1;
  // it goes through 8 bits per channel
  for (let i = 0; i < 3; i++) out[i] = Math.floor(out[i] * 255) / 255;
  return out;
}

export class WorldLook {
  /** A superflat world; undefined until somebody knows. */
  flat: boolean | undefined;
  readonly modern: boolean;
  readonly sky: SkyKind;
  /** The fog is close by everywhere: the Nether, before 1.13 also the End. */
  readonly thickFog: boolean;
  /** The clock always stands here (ticks), or goes. */
  readonly fixedTime: number | undefined;
  /** How bright light level 0 is. */
  readonly ambient: number;
  readonly weather: boolean;
  readonly clouds: boolean;
  readonly minY: number;
  readonly seaLevel: number;
  /** 26.x. */
  readonly layers: AttributeLayers | null;
  private readonly looks: BiomeLook[];

  /**
   * `own`: the biomes of the version's jar; `registry`: `WorldInfo.biomes`. `timelines`: the jar's, by name, when the
   * page has them; else the game's day as this file knows it.
   */
  constructor(readonly profile: VersionProfile, readonly dimension: Dimension, own: readonly Biome[] = [], registry?: WorldInfo['biomes'], timelines?: Record<string, unknown>) {
    const { typeData = {} } = dimension, modern = this.modern = profile.family === 'modern', name = plain(dimension.type);
    // 1.16 names the look apart from the type; a type of a server's own without one looks like the overworld
    const looks = modern ? name : plain(String(typeData.effects ?? name)), nether = looks === 'the_nether', end = looks === 'the_end';
    const skybox = modern && typeof typeData.skybox === 'string' ? typeData.skybox : undefined;
    this.sky = skybox ? (skybox === 'end' || skybox === 'none' ? skybox : 'overworld') : nether ? 'none' : end ? 'end' : 'overworld';
    this.thickFog = !modern && (nether || (end && profile.family === 'legacy'));
    this.fixedTime = typeof typeData.fixed_time === 'number' ? typeData.fixed_time : modern ? undefined : nether ? 18000 : end ? 6000 : undefined;
    this.ambient = dimension.ambientLight;
    this.weather = dimension.hasSkyLight && !dimension.hasCeiling && !end;
    this.clouds = this.sky === 'overworld';
    this.minY = dimension.minY;
    this.flat = dimension.flat;
    this.seaLevel = dimension.seaLevel;

    const count = registry ? registry.length : own.reduce((n, b) => Math.max(n, (b.id ?? -1) + 1), 0), changes: Array<Changes | null> = [];
    this.looks = [];
    for (let id = 0; id < count; id++) {
      const entry = registry?.[id], b = registry ? own.find(o => o.name === plain(entry?.name ?? '')) : own.find(o => o.id === id);
      this.looks.push(lookOf(b, entry?.data));
      if (modern) changes.push(readChanges(isObject(entry?.data) ? entry.data.attributes : b?.visual));
    }
    this.layers = null;
    if (modern) {
      const attributes = isObject(typeData.attributes) ? typeData.attributes : { ...OWN_TYPES[name] ?? OWN_TYPES.overworld, has_sky_occluder: profile.skyCover && this.sky === 'overworld' };
      this.layers = new AttributeLayers(readChanges(attributes), changes, timelinesOf(typeData, this.sky === 'overworld', timelines));
    }
  }

  biome(id: number): BiomeLook { return this.looks[id] ?? PLAINS; }

  /**
   * Whether the bottom of the world is the ground of a superflat one. When neither the server said so nor the page saw
   * enough of the ground ({@link flat}): it is when the sky can be seen from down there (`sky`: its light at `y`).
   */
  flatAt(y: number, sky: number): boolean { return this.flat ?? (sky === 15 && y < this.minY + LOW); }
  /** Below this y the sky has a black floor. */
  horizon(flat: boolean): number { return flat ? (this.modern ? this.minY : 0) : 63; }

  /** `rain`, `snow` or null for the ground at a place; `y` is where it lands. */
  precipitation(id: number, x: number, y: number, z: number): 'rain' | 'snow' | null {
    const b = this.biome(id);
    return !b.rains ? null : temperatureAt(b.temperature, x, y, z, this.modern, this.seaLevel) >= 0.15 ? 'rain' : 'snow';
  }
}

/** The timelines a dimension type names. Without a word about them the overworld has its day. */
function timelinesOf(typeData: Record<string, unknown>, overworld: boolean, jar?: Record<string, unknown>): Timeline[] {
  const { timelines } = typeData, named = timelines === undefined ? (overworld ? ['in_overworld'] : []) : (Array.isArray(timelines) ? timelines : [timelines]).map(t => plain(String(t)));
  const names = named.flatMap(n => (n === 'in_overworld' ? ['day', 'moon'] : [n]));
  if (jar) return names.filter(n => jar[n]).map(n => readTimeline(jar[n]));
  return names.includes('day') ? overworldTimelines() : [];
}

/** A biome of the jar with what the server says of it on top. */
function lookOf(b: Biome | undefined, data?: Record<string, unknown>): BiomeLook {
  const effects = isObject(data?.effects) ? data.effects : {}, from = (key: string, otherwise: Rgb): Rgb => (color(effects[key], 3) ?? color(b?.visual?.[key], 3)) as Rgb | null ?? otherwise;
  // 1.16 writes `precipitation: "none"`, later versions `has_precipitation`; through NBT false is 0
  const rains = data ? !(data.precipitation === 'none' || data.has_precipitation === false || data.has_precipitation === 0) : b?.precipitation !== false;
  return {
    temperature: typeof data?.temperature === 'number' ? data.temperature : b?.temperature ?? PLAINS.temperature, rains,
    swamp: data?.category === 'swamp' || b?.name.startsWith('swamp') === true,
    sky: from('sky_color', PLAINS.sky), fog: from('fog_color', PLAINS.fog), waterFog: from('water_fog_color', PLAINS.waterFog),
  };
}

// ---- the biomes around a place ---------------------------------------------------------------------------

/** Biome ids by world position; -1 where nothing is known. `flat`: they are the same at every height. `version`: another one when they changed. */
export interface BiomeSource { biome(x: number, y: number, z: number): number; flat?: boolean; readonly version?: number }

const KERNEL = [0, 1, 4, 6, 4, 1, 0];

/** Counts the biomes in the 6 x 6 x 6 cells of four blocks around a place, the near ones more, as fog and sky are mixed. */
export class BiomeBlend implements Around {
  count = 0;
  readonly ids = new Int32Array(216);
  readonly weights = new Float64Array(216);
  here = 0;
  private x = NaN; private y = NaN; private z = NaN;

  update(source: BiomeSource, x: number, y: number, z: number): void {
    if (Math.abs(x - this.x) < 0.05 && Math.abs(y - this.y) < 0.05 && Math.abs(z - this.z) < 0.05) return;
    this.x = x; this.y = y; this.z = z;
    this.sample(source, x, y, z);
  }
  /** The world changed: ask again. */
  forget(): void { this.x = NaN; }

  private sample(source: BiomeSource, x: number, y: number, z: number): void {
    const px = x / 4 - 0.5, py = y / 4 - 0.5, pz = z / 4 - 0.5, ix = Math.floor(px), iy = Math.floor(py), iz = Math.floor(pz);
    const weight = (i: number, part: number): number => KERNEL[i + 1] + (KERNEL[i] - KERNEL[i + 1]) * part;
    this.count = 0;
    this.here = Math.max(0, source.biome(Math.floor(x), Math.floor(y), Math.floor(z)));
    for (let k = 0; k < 6; k++) for (let i = 0; i < 6; i++) {
      const w = weight(k, pz - iz) * weight(i, px - ix), bx = (ix - 2 + i) * 4 + 2, bz = (iz - 2 + k) * 4 + 2;
      if (source.flat) { this.add(source.biome(bx, y, bz), w); continue; }
      for (let j = 0; j < 6; j++) this.add(source.biome(bx, (iy - 2 + j) * 4 + 2, bz), w * weight(j, py - iy));
    }
  }

  private add(id: number, w: number): void {
    if (id < 0 || w <= 0) return;
    for (let i = 0; i < this.count; i++) if (this.ids[i] === id) { this.weights[i] += w; return; }
    this.ids[this.count] = id;
    this.weights[this.count++] = w;
  }

  /** The mean of a colour over them. */
  mean(of: (id: number) => Rgb, out: Rgb): Rgb {
    let sum = 0;
    out[0] = out[1] = out[2] = 0;
    for (let i = 0; i < this.count; i++) {
      const c = of(this.ids[i]), w = this.weights[i];
      sum += w;
      for (let k = 0; k < 3; k++) out[k] += c[k] * w;
    }
    if (!sum) { const c = of(this.here); for (let k = 0; k < 3; k++) out[k] = c[k]; return out; }
    for (let k = 0; k < 3; k++) out[k] /= sum;
    return out;
  }
}

/** What the page has of a column's ground (the worker's `heights`): the first free y over it, and its biomes there. */
export interface Columns { get(key: string): { top: ArrayLike<number>; biomes: ArrayLike<number> } | undefined; readonly version?: number }

/** The page's biomes by column: those at the top of the ground, for every height. */
export function columnBiomes(columns: { get(key: string): { biomes: ArrayLike<number> } | undefined; readonly version?: number }): BiomeSource {
  return { flat: true, get version() { return columns.version; }, biome: (x, _y, z) => columns.get(`${x >> 4},${z >> 4}`)?.biomes[(x & 15) + 16 * (z & 15)] ?? -1 };
}

/**
 * Whether the columns around a place are those of a superflat world (or of one that is empty): most of the ground is
 * close to the bottom `minY`, whatever was built on it. Undefined while there are too few to tell.
 */
export function flatGround(columns: Columns, x: number, z: number, minY: number): boolean | undefined {
  let known = 0, low = 0;
  for (let dx = -4; dx <= 4; dx += 2) for (let dz = -4; dz <= 4; dz += 2) {
    const column = columns.get(`${Math.floor(x / 16) + dx},${Math.floor(z / 16) + dz}`);
    if (!column) continue;
    known++;
    if (column.top[0] < minY + LOW) low++;
  }
  return known < 9 ? undefined : low * 2 > known;
}
