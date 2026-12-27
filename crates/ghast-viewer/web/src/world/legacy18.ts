/**
 * 1.8.9 and 1.12.2: the look of a block that depends on what is around it (fences, stairs, doors, redstone, …).
 * The server sends only id and metadata there; the client looks at the neighbours before it draws. A handful of
 * bits says what they contribute, and a block with the same bits has the same look, so the blockstates key is
 * worked out once per state and bits.
 */
import { StateFlag } from '../shared/data.js';
import { DOWN, EAST, NORTH, P, PX, PY, PZ, SOUTH, STEP, UP, WEST, BORDER } from './geometry.js';
import type { NeighbourLook } from './mesher.js';
import type { States } from './states.js';

/** What a block is to its neighbours, by block id. */
const Is = {
  Stairs: 1, WoodFence: 1 << 1, NetherFence: 1 << 2, Gate: 1 << 3, Wall: 1 << 4, Pane: 1 << 5,
  /** A full cube one cannot walk through. */
  Cube: 1 << 6,
  /** The same of a material that is not see-through. */
  Solid: 1 << 7,
  /** Fences and walls, or panes, do not join it although it is solid. */
  NoPost: 1 << 8, NoPane: 1 << 9,
  Burns: 1 << 10, Power: 1 << 11, Chorus: 1 << 12, Snow: 1 << 13,
  /** 1.12.2: its sides, or its underside, are not whole. */
  OpenSide: 1 << 14, OpenBottom: 1 << 15,
  /** 1.8.9: panes join it. */
  Full: 1 << 16,
} as const;

/** The kinds of blocks that look around. */
const enum Look { None, Snowy, Stairs, Fence, Gate, Pane, Wall, Door, Wire, Repeater, Stem, Plant, Vine, Fire, Tripwire, Hook, Chorus }

/** Facing by the low two bits of the metadata of most blocks, and of stairs. */
const HORIZONTAL = [SOUTH, WEST, NORTH, EAST], STAIR = [EAST, WEST, SOUTH, NORTH];
const NAMES = ['down', 'up', 'north', 'south', 'west', 'east'];
/** The direction a quarter turn clockwise (seen from above) from each. */
const CLOCKWISE = [DOWN, UP, EAST, WEST, NORTH, SOUTH];
const AROUND = [NORTH, EAST, SOUTH, WEST];

const STAIRS = /_stairs$/, GATE = /fence_gate$/, SHULKER = /shulker_box$/;
const set = (names: string): Set<string> => new Set(names.split(' '));
const BURNS = set('planks double_wooden_slab wooden_slab fence spruce_fence birch_fence jungle_fence dark_oak_fence acacia_fence fence_gate spruce_fence_gate '
  + 'birch_fence_gate jungle_fence_gate dark_oak_fence_gate acacia_fence_gate oak_stairs birch_stairs spruce_stairs jungle_stairs log log2 leaves leaves2 bookshelf '
  + 'tnt tallgrass double_plant yellow_flower red_flower deadbush wool vine coal_block hay_block carpet');
const POWER = set('detector_rail lever stone_pressure_plate wooden_pressure_plate light_weighted_pressure_plate heavy_weighted_pressure_plate unlit_redstone_torch '
  + 'redstone_torch stone_button wooden_button tripwire_hook trapped_chest unpowered_comparator powered_comparator daylight_detector daylight_detector_inverted redstone_block observer');
/** Full cubes of a see-through material. */
const CLEAR = set('leaves leaves2 ice frosted_ice glass stained_glass tnt glowstone sea_lantern beacon');
const NO_POST = set('barrier melon_block pumpkin lit_pumpkin');
const NO_POST_12 = set('leaves leaves2 trapdoor iron_trapdoor beacon cauldron glass glowstone ice sea_lantern stained_glass piston sticky_piston piston_head');
const NO_PANE_12 = set('leaves leaves2 beacon cauldron glowstone ice sea_lantern piston sticky_piston piston_head melon_block pumpkin lit_pumpkin barrier');
const OPEN_12 = set('air flowing_water water flowing_lava lava sapling tallgrass deadbush yellow_flower red_flower brown_mushroom red_mushroom wheat carrots potatoes beetroots '
  + 'pumpkin_stem melon_stem nether_wart double_plant waterlily reeds cactus cake web torch unlit_redstone_torch redstone_torch fire redstone_wire lever stone_button wooden_button '
  + 'stone_pressure_plate wooden_pressure_plate light_weighted_pressure_plate heavy_weighted_pressure_plate rail golden_rail detector_rail activator_rail ladder vine tripwire '
  + 'tripwire_hook standing_sign wall_sign standing_banner wall_banner bed chest trapped_chest ender_chest anvil brewing_stand cocoa dragon_egg end_gateway end_portal end_rod '
  + 'flower_pot skull portal piston_extension chorus_plant chorus_flower structure_void wooden_door iron_door spruce_door birch_door jungle_door acacia_door dark_oak_door hopper '
  + 'fence spruce_fence birch_fence jungle_fence dark_oak_fence acacia_fence nether_brick_fence fence_gate spruce_fence_gate birch_fence_gate jungle_fence_gate '
  + 'dark_oak_fence_gate acacia_fence_gate iron_bars glass_pane stained_glass_pane cobblestone_wall');
/** Open at the sides, whole below. */
const FLOOR_12 = set('unpowered_repeater powered_repeater unpowered_comparator powered_comparator carpet daylight_detector daylight_detector_inverted enchanting_table '
  + 'end_portal_frame farmland grass_path snow_layer trapdoor iron_trapdoor');

type Props = Record<string, string>;
const HALF_SLABS = set('stone_slab wooden_slab stone_slab2 purpur_slab');

export class Legacy18 implements NeighbourLook {
  private readonly is = new Uint32Array(4096);
  private readonly look_ = new Uint8Array(4096);
  /** Page state by server state << 16 | bits. */
  private readonly cache = new Map<number, number>();
  /** File name → sorted key → visual. */
  private readonly files = new Map<string, Map<string, number>>();
  private readonly id: Record<string, number> = {};
  private readonly native: Uint32Array;

  /** `v12`: 1.12.2, otherwise 1.8.9. */
  constructor(private readonly facts: States, private readonly v12: boolean) {
    const { data, table } = facts;
    this.native = facts.native;
    for (const [file, keys] of Object.entries(data.legacy?.files ?? {})) this.files.set(file, new Map(Object.entries(keys).map(([k, v]) => [write(parse(k)), v])));
    const asks = new Uint8Array(table.count);
    for (const b of data.blocks) {
      const id = b.first >> 4, n = b.name;
      // (metadata nothing uses has no flags)
      let flags = 0;
      for (let s = b.first; s < b.first + b.count && !flags; s++) flags = table.flags[s];
      if (this.id[n] === undefined) this.id[n] = id;
      const cube = (flags & StateFlag.FullCollision) !== 0 && n !== 'air', wood = /(^|_)fence$/.test(n) && n !== 'nether_brick_fence';
      const solid = cube && !CLEAR.has(n);
      const pane = n === 'iron_bars' || n === 'glass_pane' || n === 'stained_glass_pane';
      this.is[id] |= (STAIRS.test(n) ? Is.Stairs : 0) | (wood ? Is.WoodFence : 0) | (n === 'nether_brick_fence' ? Is.NetherFence : 0) | (GATE.test(n) ? Is.Gate : 0)
        | (n === 'cobblestone_wall' ? Is.Wall : 0) | (pane ? Is.Pane : 0) | (cube ? Is.Cube : 0) | (solid ? Is.Solid : 0)
        | (NO_POST.has(n) || (v12 && (NO_POST_12.has(n) || SHULKER.test(n))) ? Is.NoPost : 0) | (v12 && (NO_PANE_12.has(n) || SHULKER.test(n)) ? Is.NoPane : 0)
        | (BURNS.has(n) || (v12 && /^(acacia|dark_oak)_stairs$/.test(n)) ? Is.Burns : 0) | (POWER.has(n) ? Is.Power : 0) | (n === 'chorus_plant' || n === 'chorus_flower' ? Is.Chorus : 0)
        | (n === 'snow' || n === 'snow_layer' ? Is.Snow : 0) | (OPEN_12.has(n) || FLOOR_12.has(n) ? Is.OpenSide : 0) | (OPEN_12.has(n) || n === 'cauldron' ? Is.OpenBottom : 0)
        | (flags & StateFlag.Opaque || /^leaves2?$|^(stained_)?glass$/.test(n) ? Is.Full : 0);
      const look = lookOf(n, v12);
      this.look_[id] = look;
      if (look) asks.fill(1, b.first, b.first + b.count);
    }
    facts.neighbours = asks;
  }

  /** The state a block at pad index `i` is drawn as. `wx`, `wy`, `wz` is the world position of the pad's section. */
  look(states: Uint16Array, i: number, state: number, wx = 0, wy = 0, wz = 0): number {
    const native = this.native[state], bits = this.bits(states, i, native, wx, wy, wz);
    if (!bits) return state;
    const key = native * 65536 + bits;
    let s = this.cache.get(key);
    if (s === undefined) { s = this.find(state, native, bits); this.cache.set(key, s); }
    return s;
  }

  /** A flower pot with its plant: `contents` as the blockstates file names it. */
  pot(state: number, contents: string): number {
    const visual = this.files.get('flower_pot')?.get(`contents=${contents}`);
    return visual === undefined ? state : this.facts.withVisual(state, visual);
  }

  // ---- what the neighbours contribute ------------------------------------------------------------------

  private bits(states: Uint16Array, i: number, native: number, wx: number, wy: number, wz: number): number {
    const at = (step: number): number => this.native[states[i + step]];
    const kind = (step: number): number => this.is[at(step) >> 4];
    const meta = native & 15;
    switch (this.look_[native >> 4]) {
      case Look.Snowy: return (native >> 4 !== this.id.dirt || meta === 2) && kind(PY) & Is.Snow ? 1 : 0;
      case Look.Stairs: return this.stairs(states, i, native);
      case Look.Fence: case Look.Wall: case Look.Pane: {
        let b = 0;
        for (let k = 0; k < 4; k++) if (this.joins(states, i, native, AROUND[k])) b |= 1 << k;
        // the post of a wall rises below anything; from 1.12 on also where the wall turns or ends
        if (this.look_[native >> 4] === Look.Wall && (at(PY) !== 0 || (this.v12 && b !== 5 && b !== 10))) b |= 16;
        return b | 32;
      }
      case Look.Gate: {
        const side = CLOCKWISE[HORIZONTAL[meta & 3]];
        return (kind(STEP[side]) | kind(STEP[side ^ 1])) & Is.Wall ? 1 : 0;
      }
      case Look.Door: {
        // the lower half knows facing and open, the upper half the hinge
        const other = at(meta & 8 ? -PY : PY);
        return other >> 4 === native >> 4 ? 16 | other & 15 : 0;
      }
      case Look.Wire: {
        let b = 0;
        for (let k = 0; k < 4; k++) b |= this.wire(states, i, AROUND[k]) << 2 * k;
        return b;
      }
      case Look.Repeater: {
        // locked by a powered repeater that points at its side
        const facing = HORIZONTAL[meta & 3];
        for (const side of [CLOCKWISE[facing], CLOCKWISE[facing] ^ 1]) {
          const n = at(STEP[side]);
          if (n >> 4 === this.id.powered_repeater && HORIZONTAL[n & 3] === side) return 1;
        }
        return 0;
      }
      case Look.Stem: {
        if (this.v12 && (meta & 7) !== 7) return 0;
        const fruit = native >> 4 === this.id.pumpkin_stem ? this.id.pumpkin : this.id.melon_block;
        for (let k = 0; k < 4; k++) if (at(STEP[AROUND[k]]) >> 4 === fruit) return k + 1;
        return 0;
      }
      case Look.Plant: { const n = at(-PY); return meta & 8 && n >> 4 === native >> 4 && !(n & 8) ? 16 | n & 7 : 0; }
      case Look.Vine: return (this.v12 ? this.wholeBelow(at(PY)) : (kind(PY) & Is.Cube) !== 0) ? 1 : 0;
      case Look.Fire: {
        if (this.holds(at(-PY)) || kind(-PY) & Is.Burns) return 0;
        let b = kind(PY) & Is.Burns ? 16 : 0;
        for (let k = 0; k < 4; k++) if (kind(STEP[AROUND[k]]) & Is.Burns) b |= 1 << k;
        if (this.v12) return b;
        // 1.8.9 mirrors the flames from block to block
        const x = wx + i % P - BORDER, y = wy + Math.floor(i / PY) - BORDER, z = wz + Math.floor(i / PZ) % P - BORDER;
        return b | (x + y + z & 1 ? 32 : 0) | (Math.trunc(x / 2) + Math.trunc(y / 2) + Math.trunc(z / 2) & 1 ? 64 : 0);
      }
      case Look.Tripwire: {
        let b = 0;
        for (let k = 0; k < 4; k++) {
          const d = AROUND[k], n = at(STEP[d]);
          if (n >> 4 === this.id.tripwire_hook ? HORIZONTAL[n & 3] === (d ^ 1) : n >> 4 === native >> 4 && (this.v12 || (n & 2) === (meta & 2))) b |= 1 << k;
        }
        return b;
      }
      case Look.Hook: return this.holds(at(-PY)) ? 1 : 0;
      case Look.Chorus: {
        let b = 0;
        for (let d = 0; d < 6; d++) if (kind(STEP[d]) & Is.Chorus || (d === DOWN && at(STEP[d]) >> 4 === this.id.end_stone)) b |= 1 << d;
        return b;
      }
      default: return 0;
    }
  }

  /** Whether a fence, wall or pane reaches out to its neighbour in direction `d`. */
  private joins(states: Uint16Array, i: number, native: number, d: number): boolean {
    const n = this.native[states[i + STEP[d]]], k = this.is[n >> 4], own = this.is[native >> 4];
    const whole = this.v12 ? this.wholeSide(states, i + STEP[d], n, d ^ 1) : (k & Is.Solid) !== 0;
    if (own & Is.Pane) return (k & Is.Pane) !== 0 || (this.v12 ? whole && !(k & Is.NoPane) : (k & Is.Full) !== 0);
    // before 1.12 a gate joins whichever way it stands
    if (k & Is.Gate) return !this.v12 || HORIZONTAL[n & 3] >> 1 === CLOCKWISE[d] >> 1;
    const like = Is.WoodFence | Is.NetherFence | Is.Wall;
    return (k & own & like) !== 0 || (whole && !(k & Is.NoPost));
  }

  /** 1.12.2: the side of a block that looks to `d` is whole, so that posts, panes and vines hold on to it. */
  private wholeSide(states: Uint16Array, i: number, native: number, d: number): boolean {
    const id = native >> 4, k = this.is[id], meta = native & 15;
    if (k & Is.Stairs) {
      const shape = this.stairs(states, i, native), facing = STAIR[meta & 3];
      if (shape > 2) return false;
      // the high side, and in an inner corner the one it turns to
      return facing === d || (shape === 1 && facing === (CLOCKWISE[d] ^ 1)) || (shape === 2 && facing === CLOCKWISE[d]);
    }
    if (id === this.id.piston || id === this.id.sticky_piston) return !(meta & 8) || (meta & 7) === (d ^ 1);
    if (id === this.id.piston_head) return (meta & 7) === d;
    return !(k & Is.OpenSide) && !this.halfSlab(id);
  }

  /** 1.12.2: the same for the underside. */
  private wholeBelow(native: number): boolean {
    const id = native >> 4, k = this.is[id], meta = native & 15;
    if (k & Is.Stairs) return !(meta & 4);
    if (this.halfSlab(id)) return !(meta & 8);
    if (id === this.id.trapdoor || id === this.id.iron_trapdoor) return !(meta & 12);
    if (id === this.id.piston || id === this.id.sticky_piston) return !(meta & 8) || (meta & 7) === UP;
    if (id === this.id.piston_head) return (meta & 7) === DOWN;
    return !(k & Is.OpenBottom);
  }

  private halfSlab(id: number): boolean {
    const b = this.facts.data.blocks;
    return (this.slabs ??= new Set(b.filter(v => HALF_SLABS.has(v.name)).map(v => v.first >> 4))).has(id);
  }
  private slabs: Set<number> | null = null;

  /** The top of a block bears what stands on it. */
  private holds(native: number): boolean {
    const id = native >> 4, k = this.is[id], meta = native & 15;
    if (k & Is.Stairs) return (meta & 4) !== 0;
    if (this.halfSlab(id)) return (meta & 8) !== 0;
    if (id === this.id.hopper) return true;
    if (id === this.id.snow_layer) return (meta & 7) === (this.v12 ? 7 : 6);
    if (this.v12 && (id === this.id.piston || id === this.id.sticky_piston)) return !(meta & 8) || (meta & 7) === DOWN;
    if (this.v12 && id === this.id.piston_head) return (meta & 7) === UP;
    return (k & Is.Solid) !== 0;
  }

  /** 0 straight, 1 inner right, 2 inner left, 3 outer right, 4 outer left. */
  private stairs(states: Uint16Array, i: number, native: number): number {
    const facing = STAIR[native & 3], left = CLOCKWISE[facing] ^ 1;
    const stairs = (d: number): number => {
      const n = this.native[states[i + STEP[d]]];
      return this.is[n >> 4] & Is.Stairs && (n & 4) === (native & 4) ? STAIR[n & 3] : -1;
    };
    // a turned one behind makes an outer corner, one in front an inner one, unless its like goes on beside it
    const back = stairs(facing), front = stairs(facing ^ 1);
    let shape = 0;
    if (back >= 0 && back >> 1 !== facing >> 1 && stairs(back ^ 1) !== facing) shape = back === left ? 4 : 3;
    else if (front >= 0 && front >> 1 !== facing >> 1 && stairs(front) !== facing) shape = front === left ? 2 : 1;
    // 1.8.9 names the corners of upside-down stairs the other way round
    return shape && !this.v12 && native & 4 ? (shape - 1 ^ 1) + 1 : shape;
  }

  /** Redstone wire towards `d`: 0 nothing, 1 flat, 2 up the block there. */
  private wire(states: Uint16Array, i: number, d: number): number {
    const to = i + STEP[d], n = this.native[states[to]], k = this.is[n >> 4], wire = this.id.redstone_wire;
    const isWire = (at: number): boolean => this.native[states[at]] >> 4 === wire;
    // what stops a wire: 1.8.9 any full cube, 1.12.2 a solid one that gives no power
    const stops = (kind: number): boolean => (this.v12 ? (kind & (Is.Solid | Is.Power)) === Is.Solid : (kind & Is.Cube) !== 0);
    const id = n >> 4;
    const joins = id === wire || (id === this.id.unpowered_repeater || id === this.id.powered_repeater ? HORIZONTAL[n & 3] >> 1 === d >> 1
      : id === this.id.observer ? (n & 7) === d : (k & Is.Power) !== 0);
    if (joins || (!stops(k) && isWire(to - PY))) return 1;
    if (stops(this.is[this.native[states[i + PY]] >> 4]) || !isWire(to + PY)) return 0;
    if (!this.v12) return k & Is.Cube ? 2 : 0;
    return this.holds(n) || id === this.id.glowstone ? (k & Is.Cube ? 2 : 1) : 0;
  }

  // ---- bits to a blockstates key ------------------------------------------------------------------------

  private find(state: number, native: number, bits: number): number {
    const base = this.facts.data.legacy?.states[native];
    if (!base) return state;
    let [file, key] = base;
    const look = this.look_[native >> 4], yes = (on: number): string => (on ? 'true' : 'false'), change: Props = {};
    const sides = (): void => { for (let k = 0; k < 4; k++) change[NAMES[AROUND[k]]] = yes(bits >> k & 1); };
    switch (look) {
      case Look.Snowy: change.snowy = 'true'; break;
      case Look.Stairs: change.shape = ['straight', 'inner_right', 'inner_left', 'outer_right', 'outer_left'][bits]; break;
      case Look.Fence: case Look.Pane: case Look.Tripwire: sides(); break;
      case Look.Wall: sides(); change.up = yes(bits & 16); break;
      case Look.Gate: change.in_wall = 'true'; break;
      case Look.Door:
        // (two halves of the same kind on each other know nothing of what they lack)
        if ((native & 8) === (bits & 8)) return state;
        if (native & 8) { change.facing = NAMES[CLOCKWISE[HORIZONTAL[bits & 3]] ^ 1]; change.open = yes(bits & 4); } else change.hinge = bits & 1 ? 'right' : 'left';
        break;
      case Look.Wire: for (let k = 0; k < 4; k++) change[NAMES[AROUND[k]]] = ['none', 'side', 'up'][bits >> 2 * k & 3]; break;
      case Look.Repeater: change.locked = 'true'; break;
      case Look.Stem: key = ''; change.facing = NAMES[AROUND[bits - 1]]; break;
      case Look.Plant: file = this.facts.data.legacy!.states[native & ~15 | bits & 7]?.[0] ?? file; break;
      case Look.Vine: change.up = 'true'; break;
      case Look.Fire:
        sides();
        if (this.v12) change.up = yes(bits & 16);
        else { change.alt = yes(bits & 32); change.flip = yes(bits & 64); change.upper = bits & 16 ? (bits & 32 ? '1' : '2') : '0'; }
        break;
      case Look.Hook: change.suspended = 'false'; break;
      case Look.Chorus: for (let d = 0; d < 6; d++) change[NAMES[d]] = yes(bits >> d & 1); break;
    }
    const props = parse(key);
    // a stem that has found its fruit has no age any more; others keep to the properties their file asks for
    for (const [name, value] of Object.entries(change)) if (look === Look.Stem || props[name] !== undefined) props[name] = value;
    const visual = this.files.get(file)?.get(write(props));
    return visual === undefined ? state : this.facts.withVisual(state, visual);
  }
}

function lookOf(name: string, v12: boolean): Look {
  if (STAIRS.test(name)) return Look.Stairs;
  if (GATE.test(name)) return Look.Gate;
  if (/(^|_)fence$/.test(name)) return Look.Fence;
  if (/_door$/.test(name)) return Look.Door;
  switch (name) {
    case 'grass': case 'mycelium': case 'dirt': return Look.Snowy;
    case 'iron_bars': case 'glass_pane': case 'stained_glass_pane': return Look.Pane;
    case 'cobblestone_wall': return Look.Wall;
    case 'redstone_wire': return Look.Wire;
    case 'unpowered_repeater': case 'powered_repeater': return Look.Repeater;
    case 'pumpkin_stem': case 'melon_stem': return Look.Stem;
    case 'double_plant': return Look.Plant;
    case 'vine': return Look.Vine;
    case 'fire': return Look.Fire;
    case 'tripwire': return Look.Tripwire;
    case 'tripwire_hook': return v12 ? Look.None : Look.Hook;
    case 'chorus_plant': return Look.Chorus;
    default: return Look.None;
  }
}

function parse(key: string): Props {
  const out: Props = {};
  if (key !== 'normal') for (const part of key.split(',')) { const at = part.indexOf('='); if (at > 0) out[part.slice(0, at)] = part.slice(at + 1); }
  return out;
}
const write = (p: Props): string => Object.keys(p).sort().map(k => `${k}=${p[k]}`).join(',');

const SAPLINGS = ['oak', 'spruce', 'birch', 'jungle', 'acacia', 'dark_oak'];
const FLOWERS = ['rose', 'blue_orchid', 'allium', 'houstonia', 'red_tulip', 'orange_tulip', 'white_tulip', 'pink_tulip', 'oxeye_daisy'];

/** What a flower pot holds, as its blockstates file names it, from the item in its block entity. */
export function potContents(item: string, data: number): string {
  switch (item.replace(/^minecraft:/, '')) {
    case 'red_flower': return FLOWERS[data] ?? 'rose';
    case 'yellow_flower': return 'dandelion';
    case 'sapling': return `${SAPLINGS[data] ?? 'oak'}_sapling`;
    case 'tallgrass': return data === 2 ? 'fern' : data === 0 ? 'dead_bush' : 'empty';
    case 'deadbush': return 'dead_bush';
    case 'cactus': return 'cactus';
    case 'red_mushroom': return 'mushroom_red';
    case 'brown_mushroom': return 'mushroom_brown';
    default: return 'empty';
  }
}
