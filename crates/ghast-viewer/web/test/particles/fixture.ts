/** Particles without a page: a small world of made-up blocks, pictures and dice. */
import { STATES_LAYOUT, type StateTable } from '../../src/shared/data.js';
import type { ParticlesFile } from '../../src/shared/gui-data.js';
import type { ItemsFile } from '../../src/shared/item-data.js';
import { BlockFacts } from '../../src/render/entity/blockfacts.js';
import { Ambient, type Blocks } from '../../src/render/particles/ambient.js';
import { Events } from '../../src/render/particles/events.js';
import { KINDS } from '../../src/render/particles/kinds.js';
import { Matter } from '../../src/render/particles/matter.js';
import { Sprites } from '../../src/render/particles/sprites.js';
import { ParticleSystem, type Particle } from '../../src/render/particles/system.js';
import { LAVA, WATER } from '../../src/world/box.js';
import type { DataSet } from '../../src/world/dataset.js';
import { OPAQUE, build, cube, type Fixture } from '../world/fixture.js';

/** Dice that throw these numbers over and over. */
export function dice(...numbers: number[]): () => number { let i = 0; return () => numbers[i++ % numbers.length]; }
/** Random ones, the same in every run. */
export function seeded(seed = 1): () => number {
  let a = seed;
  return () => { a = (a + 0x6d2b79f5) | 0; let t = Math.imul(a ^ (a >>> 15), 1 | a); t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t; return ((t ^ (t >>> 14)) >>> 0) / 4294967296; };
}

/** Every type the page knows has one picture, but for `smoke` with eight and what the older versions do not have. */
function pictures(names: readonly string[]): ParticlesFile {
  const particles = Object.fromEntries(names.map((n) => [n, ['dot']]));
  particles.smoke = Array.from({ length: 8 }, (_, i) => `puff_${7 - i}`);
  return { w: 64, h: 32, sprites: { dot: [0, 0, 8, 8], ...Object.fromEntries(Array.from({ length: 8 }, (_, i) => [`puff_${i}`, [i * 8, 8, 8, 8]])) } as ParticlesFile['sprites'], particles };
}

const TWO: [string, string[]] = ['lit', ['true', 'false']], SIDES: [string, string[]] = ['facing', ['north', 'south', 'west', 'east']];

/** Blocks with something to give off. Textures: 0 none, 1 stone, 2 leaves, 3 glass. */
export function blocks(): Fixture {
  const f = build([cube(0), cube(1), cube(2, { tint: 0 }), cube(3)], [{ model: 0 }, { model: 1 }, { model: 2 }, { model: 3 }], {
    air: { flags: 1 }, stone: { ...OPAQUE, visuals: [[1]] }, slab: { visuals: [[1]], outline: 2 }, torch: { outline: 4 }, wall_torch: { states: 4, props: [1] },
    oak_leaves: { ...OPAQUE, visuals: [[2]], tint: ['foliage'] }, grass_block: { ...OPAQUE, visuals: [[1]], tint: ['grass_block'] }, glass: { ...OPAQUE, visuals: [[3]] },
    sand: { ...OPAQUE, visuals: [[1]] }, water: { fluid: 'water', fluids: [1 << 5 | 8] }, lava: { fluid: 'lava', fluids: [2 << 5 | 8] },
    furnace: { ...OPAQUE, visuals: Array(8).fill([1]), props: [1, 0] }, campfire: { states: 2, props: [0], entity: 'campfire' }, note_block: { ...OPAQUE, visuals: Array(25).fill([1]), props: [2] },
  }, [TWO, SIDES, ['note', Array.from({ length: 25 }, (_, i) => String(i))]]);
  f.data.textures = [0, 1, 2, 3].map((i) => ({ name: `block/${i}`, size: 2, at: i * 20, ...(i === 3 ? { alpha: 2 as const } : {}) }));
  f.data.fluids = { water: { still: 1, flow: 1 }, lava: { still: 1, flow: 1 } };
  return f;
}

function fileOf(t: StateTable): ArrayBuffer {
  const file = new ArrayBuffer(STATES_LAYOUT.header + t.count * (STATES_LAYOUT.u16.length * 2 + STATES_LAYOUT.u8.length));
  new Uint32Array(file, 0, 4).set([STATES_LAYOUT.magic, STATES_LAYOUT.format, t.count, 0]);
  let at: number = STATES_LAYOUT.header;
  for (const k of STATES_LAYOUT.u16) { new Uint16Array(file, at, t.count).set(t[k]); at += t.count * 2; }
  for (const k of STATES_LAYOUT.u8) { new Uint8Array(file, at, t.count).set(t[k]); at += t.count; }
  return file;
}

/** Blocks by place; nothing is known beyond 20 blocks from the middle. */
export class Site implements Blocks {
  readonly set = new Map<string, number>();
  /** The floor's height; below it is stone. */
  floor = 0;
  constructor(private readonly f: Fixture) {}
  put(x: number, y: number, z: number, state: number): void { this.set.set(`${x},${y},${z}`, state); }
  clear(x: number, y: number, z: number): void { this.put(Math.floor(x), Math.floor(y), Math.floor(z), 0); }
  stateAt(x: number, y: number, z: number): number {
    if (Math.max(Math.abs(x), Math.abs(y), Math.abs(z)) > 20) return -1;
    return this.set.get(`${Math.floor(x)},${Math.floor(y)},${Math.floor(z)}`) ?? (y < this.floor ? this.f.id.stone : 0);
  }
  private outline(x: number, y: number, z: number): number[] { return this.f.data.shapes[this.f.table.outline[Math.max(0, this.stateAt(x, y, z))]]; }
  shapeAt(x: number, y: number, z: number): number {
    const state = Math.max(0, this.stateAt(x, y, z)), fluid = this.f.table.fluid[state] >> 5, o = this.outline(x, y, z);
    return fluid ? (fluid === 1 ? WATER : LAVA) : o.length && o[0] === 0 ? o[4] : 0;
  }
  lightAt(): number { return 0xf0; }
  outlineOf(x: number, y: number, z: number): number[][] { const o = this.outline(x, y, z); return o.length ? [o.map((v) => v / 16)] : []; }
}

/** Everything the page puts together, for a version. */
export function particles(era = 26, r: () => number = seeded(), names: readonly string[] = Object.keys(KINDS)): { s: ParticleSystem; site: Site; events: Events; ambient: Ambient; matter: Matter; sprites: Sprites; f: Fixture } {
  const f = blocks(), site = new Site(f), family = era < 13 ? 'legacy' : era < 20 ? 'classic' : 'modern', pack = new ArrayBuffer(80);
  // the leaves are grey, their mean is half as bright
  new Uint8Array(pack).fill(128, 40, 60);
  const biomes = [{ name: 'plains', id: 0, temperature: 0.8, downfall: 0.4, water: 0x3f76e4, foliage: 0x336699 }, { name: 'warped_forest', id: 1, temperature: 2, downfall: 0, water: 0x3f76e4, visual: { ambient_particles: { modifier: 'append', argument: [{ particle: { type: 'minecraft:warped_spore' }, probability: 0.5 }] } } }];
  const set: DataSet = { id: '26.4.1', family, blocks: f.data, states: fileOf(f.table), pack, biomes, colormaps: new ArrayBuffer(0) };
  const sprites = new Sprites(pictures(names)), facts = new BlockFacts(set), items = { textures: [{ name: 'item/0', size: 1, at: 0 }, { name: 'item/bread', size: 2, at: 0 }], models: [{}, { flat: [1] }], items: { bread: 1 }, displays: [{}], potions: {} } as unknown as ItemsFile;
  const matter = new Matter(set, facts, [0, 101, 102, 103], sprites, { items: () => items, itemTexture: () => ({ px: Uint32Array.of(1, 2, 3, 4), w: 2, h: 2 }) }, () => 0);
  const s = new ParticleSystem(4000, r);
  s.use(matter, era);
  s.box = site;
  matter.world(null);
  return { s, site, f, matter, sprites, events: new Events(s, () => site, matter), ambient: new Ambient(s, () => site, facts, matter, biomes, () => 0) };
}

/** Those there are, by type (of types that do the same by the first of them). */
export function census(s: ParticleSystem): Record<string, number> {
  const out: Record<string, number> = {}, names = new Map(Object.entries(KINDS).reverse().map(([n, k]) => [k, n]));
  for (const p of living(s)) { const n = names.get(p.kind) ?? '?'; out[n] = (out[n] ?? 0) + 1; }
  return out;
}
export const living = (s: ParticleSystem): Particle[] => s.pool.slice(0, s.count);
