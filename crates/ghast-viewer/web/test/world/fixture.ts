/** A small hand-made data set for the world worker's tests: no game data, every feature of the contract. */
import { STATES_LAYOUT, StateFlag as F, type BlockElement, type BlockFace, type BlockInfo, type BlockModel, type BlocksFile, type Dir, type Family, type ModelRef, type StateTable, type Visual } from '../../src/shared/data.js';
import { States } from '../../src/world/states.js';
import { Store, type ColumnData, type SectionData } from '../../src/world/store.js';

export const DIRS: Dir[] = ['down', 'up', 'north', 'south', 'west', 'east'];
/** Side shapes after none, whole and never: the lower and the upper half of one of the four sides. */
export const LOWER = 3, UPPER = 4;
const FULL_ROWS = new Array(16).fill(0xffff);
const half = (upper: boolean): number[] => FULL_ROWS.map((_, y) => ((y >= 8) === upper ? 0xffff : 0));

/** What a block needs besides its models; everything has a default for a plain, unlit block without faces to hide. */
export interface Def extends Partial<Omit<BlockInfo, 'name' | 'first' | 'count'>> {
  /** One visual per state, as indices into `refs`; default: draws nothing. */
  visuals?: Visual[];
  flags?: number;
  glow?: number;
  dim?: number;
  own?: number[];
  cover?: number[];
  groups?: number[];
  outline?: number;
  /** Default: the outline. */
  camera?: number;
  /** Per state. */
  fluids?: number[];
  states?: number;
  /** Side and flag overrides of single states. */
  each?: (state: number) => Partial<Def>;
}

export interface Fixture { data: BlocksFile; table: StateTable; id: Record<string, number> }

/** The state table as the file the page gets. */
export function stateFile(t: StateTable): ArrayBuffer {
  const file = new ArrayBuffer(STATES_LAYOUT.header + t.count * ((STATES_LAYOUT.u16.length + STATES_LAYOUT.u16More.length) * 2 + STATES_LAYOUT.u8.length)), head = new Uint32Array(file, 0, 4);
  head.set([STATES_LAYOUT.magic, STATES_LAYOUT.format, t.count, 0]);
  let at: number = STATES_LAYOUT.header;
  for (const k of STATES_LAYOUT.u16) { new Uint16Array(file, at, t.count).set(t[k]); at += t.count * 2; }
  for (const k of STATES_LAYOUT.u8) { new Uint8Array(file, at, t.count).set(t[k]); at += t.count; }
  for (const k of STATES_LAYOUT.u16More) { new Uint16Array(file, at, t.count).set(t[k]!); at += t.count * 2; }
  return file;
}

export function cube(tex: number, more: Partial<BlockFace> = {}): BlockModel {
  return { elements: [box([0, 0, 0], [16, 16, 16], tex, more)] };
}

/** A box with every face; those on the block's sides are culled there. */
export function box(from: [number, number, number], to: [number, number, number], tex: number, more: Partial<BlockFace> = {}): BlockElement {
  const faces: BlockElement['faces'] = {};
  const at = [from[1] === 0, to[1] === 16, from[2] === 0, to[2] === 16, from[0] === 0, to[0] === 16];
  const uv: Array<[number, number, number, number]> = [
    [from[0], 16 - to[2], to[0], 16 - from[2]], [from[0], from[2], to[0], to[2]],
    [16 - to[0], 16 - to[1], 16 - from[0], 16 - from[1]], [from[0], 16 - to[1], to[0], 16 - from[1]],
    [from[2], 16 - to[1], to[2], 16 - from[1]], [16 - to[2], 16 - to[1], 16 - from[2], 16 - from[1]],
  ];
  DIRS.forEach((d, i) => { faces[d] = { uv: uv[i], tex, ...(at[i] ? { cull: d } : {}), ...more }; });
  return { from, to, faces };
}

export function build(models: BlockModel[], refs: ModelRef[], defs: Record<string, Def>, properties: Array<[string, string[]]> = []): Fixture {
  const blocks: BlockInfo[] = [], id: Record<string, number> = {}, visuals: Visual[] = [[], [0]];
  const sideSets = [[0, 0, 0, 0, 0, 0]], groupSets = [[0, 0, 0, 0, 0, 0]];
  const set = (sets: number[][], s: number[] | undefined): number => {
    const i = sets.findIndex(v => String(v) === String(s ?? sets[0]));
    return i < 0 ? sets.push(s!) - 1 : i;
  };
  const rows: Array<Record<string, number>> = [];
  for (const [name, d] of Object.entries(defs)) {
    const count = d.states ?? d.visuals?.length ?? d.fluids?.length ?? 1, first = rows.length;
    const { visuals: v, flags, glow, dim, own, cover, groups, outline, camera, fluids, states, each, ...info } = d;
    blocks.push({ name, first, count, ...info });
    id[name] = first;
    for (let i = 0; i < count; i++) {
      const s = { flags, glow, dim, own, cover, groups, outline, camera, ...each?.(i) };
      rows.push({
        visual: v?.[i]?.length ? visuals.push(v[i]) - 1 : 0, own: set(sideSets, s.own), cover: set(sideSets, s.cover), groups: set(groupSets, s.groups),
        outline: s.outline ?? 0, camera: s.camera ?? s.outline ?? 0, flags: s.flags ?? F.Permeable, light: (s.glow ?? 0) << 4 | (s.dim ?? 0), fluid: fluids?.[i] ?? 0,
      });
    }
  }
  const u16 = (k: string): Uint16Array => Uint16Array.from(rows, r => r[k]), u8 = (k: string): Uint8Array => Uint8Array.from(rows, r => r[k]);
  return {
    id,
    table: { count: rows.length, visual: u16('visual'), own: u16('own'), cover: u16('cover'), groups: u16('groups'), outline: u16('outline'), flags: u16('flags'), light: u8('light'), fluid: u8('fluid'), camera: u16('camera') },
    data: {
      textures: [], models, refs, visuals, blocks, properties, sideSets, groupSets, sides: [new Array(16).fill(0), FULL_ROWS, FULL_ROWS, half(false), half(true)],
      shapes: [[], [0, 0, 0, 16, 16, 16], [0, 0, 0, 16, 8, 16], [0, 8, 0, 16, 16, 16], [7, 0, 7, 9, 10, 9]], fluids: { water: { still: 20, flow: 21, overlay: 22 }, lava: { still: 23, flow: 24 } }, destroy: [],
    },
  };
}

const ALL = [1, 1, 1, 1, 1, 1];
export const OPAQUE: Partial<Def> = { flags: F.Opaque | F.Dark | F.FullCollision | F.StopsRain | F.Solid, dim: 15, own: ALL, cover: ALL, outline: 1 };
const water = (falling: boolean, amount: number): number => 1 << 5 | (falling ? 16 : 0) | amount;

/** Textures by number: 1 stone, 2 dirt, 3 glass, 4 leaves, 5 grass side, 6 overlay, 7 torch, 8 slab, 9 cross. */
export function world(): Fixture {
  const models: BlockModel[] = [
    cube(0), cube(1), cube(2), cube(3, { layer: 1 }), cube(4, { layer: 1, tint: 0 }),
    { elements: [box([0, 0, 0], [16, 16, 16], 5), box([0, 0, 0], [16, 16, 16], 6, { layer: 1, tint: 0 })] },
    { ao: false, elements: [box([7, 0, 7], [9, 10, 9], 7)] },
    { elements: [box([0, 0, 0], [16, 8, 16], 8)] },
    { elements: [box([0, 8, 0], [16, 16, 16], 8)] },
    { ao: false, elements: [{ from: [0.8, 0, 8], to: [15.2, 16, 8], shade: false, rot: { origin: [8, 8, 8], angles: [0, 45, 0], rescale: true }, faces: { north: { uv: [0, 0, 16, 16], tex: 9, layer: 1, tint: 0 }, south: { uv: [0, 0, 16, 16], tex: 9, layer: 1, tint: 0 } } }] },
  ];
  // refs 0..9 are the models as they are, then turned stone
  const refs: ModelRef[] = [...models.map((_, model) => ({ model })), { model: 1, y: 90 }, { model: 1, y: 180 }, { model: 1, y: 270 }];
  const slab = (i: number): Partial<Def> => {
    const cover = i === 0 ? [1, 0, LOWER, LOWER, LOWER, LOWER] : [0, 1, UPPER, UPPER, UPPER, UPPER];
    return { own: cover, cover, outline: 2 + i };
  };
  return build(models, refs, {
    air: { flags: F.Air | F.Permeable },
    stone: { ...OPAQUE, visuals: [[[[1, 1], [10, 1], [11, 1], [12, 1]]]] },
    dirt: { ...OPAQUE, visuals: [[2]] },
    grass_block: { ...OPAQUE, visuals: [[5]], tint: ['grass_block'] },
    glass: { visuals: [[3]], groups: ALL, own: ALL, outline: 1, flags: F.Permeable | F.FullCollision | F.StopsRain | F.Solid },
    oak_leaves: { visuals: [[4]], tint: ['foliage'], dim: 1, own: ALL, outline: 1, flags: F.Dark | F.FullCollision | F.StopsRain | F.Solid },
    torch: { visuals: [[6]], glow: 14, outline: 4, camera: 0 },
    glowstone: { ...OPAQUE, visuals: [[1]], glow: 15 },
    slab: { visuals: [[7], [8]], props: [0], flags: F.ShapeLight | F.StopsRain | F.Solid, each: slab },
    water: { fluid: 'water', fluids: [water(false, 8), ...[7, 6, 5, 4, 3, 2, 1].map(a => water(false, a)), water(true, 8)], dim: 1, flags: F.StopsRain },
    wet_slab: { visuals: [[7], [8]], props: [0], fluids: [water(false, 8), water(false, 8)], dim: 1, flags: F.ShapeLight | F.StopsRain | F.Solid, each: slab },
    short_grass: { visuals: [[9]], tint: ['grass'], offset: [0.25, 0.2], outline: 1, camera: 0 },
    chest: { entity: 'chest', flags: F.StopsRain | F.Solid },
    // solid, but nothing is stopped by it; and the other way round
    cobweb: { visuals: [[9]], dim: 1, outline: 1, camera: 0, flags: F.Permeable | F.Solid },
    chorus_flower: { visuals: [[1]], dim: 1, outline: 1, flags: F.FullCollision },
    moss: { visuals: [[1]], ...OPAQUE, flags: OPAQUE.flags! & ~F.Opaque | F.Emissive, dim: 1 },
  }, [['half', ['bottom', 'top']]]);
}

/** Section data from a function over the block positions of the world. */
export function column(cx: number, cz: number, minY: number, rows: number, at: (x: number, y: number, z: number) => number, biome: ColumnData['biomes'] = { kind: 'cells', sections: [] }): ColumnData {
  const sections: Array<SectionData | null> = [];
  for (let sy = 0; sy < rows; sy++) {
    const cells = new Uint8Array(4096), palette: number[] = [];
    for (let c = 0; c < 4096; c++) {
      const s = at(cx * 16 + (c & 15), minY + sy * 16 + (c >> 8), cz * 16 + (c >> 4 & 15));
      let i = palette.indexOf(s);
      if (i < 0) i = palette.push(s) - 1;
      cells[c] = i;
    }
    sections.push(palette.length === 1 ? (palette[0] === 0 ? null : { palette, cells: null }) : { palette, cells });
  }
  return { cx, cz, sections, biomes: biome };
}

export function store(f: Fixture, minY: number, rows: number, sky = true, family: Family = 'modern', id = '26.4.1'): Store {
  const s = new Store(new States(f.data, f.table, id, family));
  s.configure({ minY, rows, sky }, 2);
  return s;
}

/** Small deterministic random numbers for the fuzz tests. */
export function random(seed: number): (n: number) => number {
  let a = seed >>> 0;
  return (n) => {
    a = a + 0x6d2b79f5 >>> 0;
    let t = Math.imul(a ^ a >>> 15, a | 1);
    t ^= t + Math.imul(t ^ t >>> 7, t | 61);
    return ((t ^ t >>> 14) >>> 0) % n;
  };
}
