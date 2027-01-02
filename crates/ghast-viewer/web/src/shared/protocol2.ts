/**
 * Wire revision 2, the page's side: message ids 32 and up (docs/protocol.md has the whole format; the server
 * writes it in src/protocol2). Framing, readers and the messages both revisions share (POSE, MOVES, TIME, …) are in
 * `protocol.ts`. No DOM imports here: the page, the worker and the tests read it.
 *
 * Differences from revision 1: every y is the world's own, block states are the session version's own ids (1.8.9 and
 * 1.12.2: `id << 4 | meta`), columns have the dimension's full height and no light (the page computes it).
 *
 * Tests read `tests/fixtures/frames2.json`, bytes the server's encoders wrote: both sides stay the same format.
 */
import { Reader, Writer, readJson } from './protocol.js';
import type { AssetRef } from './data.js';

export const PROTOCOL2 = 2;

/** Server → page, revision 2. HELLO, STATE, UNLOAD, POSE, MOVES, REMOVE, TIME, … keep their ids (`S` in protocol.ts). */
export const S2 = {
  WORLD: 32, COLUMN: 33, BLOCKS2: 34, TILES: 35, BIOMES: 37, CRACKS2: 38,
  SPAWN2: 39, META: 40, EQUIP2: 41, INVENTORY2: 42, WINDOW: 43, STATUS: 44, EFFECTS: 45, TABLIST: 46, TEAMS: 47,
  SCORES: 48, BOSSBARS: 49, TITLE: 50, ACTIONBAR: 51, CHAT: 52, COOLDOWNS: 53,
  BLOCKEVENT: 54, LIDS: 55, COLUMNS_DONE: 56, PARTICLES2: 57, WORLDEVENT: 58, BLAST: 59, BORDER: 61,
} as const;

/** Page → server, revision 2, besides `C` of protocol.ts. */
export const C2 = { WANT: 4 } as const;

/**
 * What a page can do without: the bits of WANT. The world, the entities and the pose always come.
 * HUD: STATUS, INVENTORY2, WINDOW, EFFECTS, COOLDOWNS. SOCIAL: TABLIST, TEAMS, SCORES, BOSSBARS, TITLE, ACTIONBAR, CHAT.
 * FX: PARTICLES2, WORLDEVENT, BLAST.
 */
export const CHANNEL = { HUD: 1, SOCIAL: 2, FX: 4, ALL: 7 } as const;

/**
 * The message that says which channels the page wants from now on; before the first one it gets all. What it did
 * without costs the bot nothing. A channel that is wanted again begins with everything there is (`clear`).
 */
export function wantMessage(channels: number): Uint8Array { return new Writer(5).u8(C2.WANT).u32(channels).done(); }

/** Codes of EVENTS besides `EVENT` of protocol.ts. From GAME on: the game's own entity events (status), less 128. */
export const EVENT2 = { OFF_HAND: 3, CRIT: 4, MAGIC_CRIT: 5, GAME: 128 } as const;
/** Flags of ESTATE besides `EFLAG`, from 1.9 on: drawn with an outline; flies with an elytra. */
export const EFLAG2 = { GLOW: 64, GLIDE: 128 } as const;

/** The JSON of HELLO in revision 2. `game` and `assets` are missing before the bot joins: STATE has them then. */
export interface Hello2 {
  protocol: 2;
  /** The session's version: `1.8.9`, `1.12.2`, `1.16.5`, `26.4.1`, … */
  game?: string;
  assets?: AssetRef;
  account: string;
  mode: string;
  viewDistance: number;
  /** The server's clock, ms. */
  now: number;
  replay?: { name: string; start: number; duration: number };
  /** A hash of the page's script and worker as this server has them, the same as in `window.__VIEWER`. */
  build?: string;
}

/** A text component as the server sent it: a string (perhaps with § codes), an object, or a list of them. */
export type Text = string | { [key: string]: unknown } | Text[];

/** A dye by name: `white`, `orange`, …, `light_gray`, … */
export type Dye = string;

/** An item stack, reduced to what is drawn or named in a tooltip. A field that is missing has the default. */
export interface Item {
  /** `minecraft:diamond_sword`; 1.8.9 and 1.12.2 in their own names (`minecraft:dye`, the meta in `damage`). */
  id: string;
  /** Default 1. */
  count?: number;
  /** Wear, or the meta of 1.8.9 / 1.12.2. */
  damage?: number;
  /** The damage it breaks at. Missing: no durability bar. */
  max?: number;
  /** The enchantment glint: enchanted, or a component says so. false: never, also for what glitters by itself (`ItemsFile.foil`). */
  glint?: boolean;
  /** Dyed colour, 0xRRGGBB. */
  dye?: number;
  trim?: { material: string; pattern: string };
  /** The `item_model` component, when it is not the item's own. */
  model?: string;
  /** Custom model data: the number of 1.14 to 1.21.3, later the component's lists. */
  cmd?: number | { floats?: number[]; flags?: boolean[]; strings?: string[]; colors?: number[] };
  /** What a potion, a tipped arrow, … is of: `minecraft:swiftness` (from 1.9 on; 1.8.9: `damage` says it). Its colour: `ItemsFile.potions`. */
  brew?: string;
  /** Potion colour, 0xRRGGBB, when the server gave the item one of its own. */
  potion?: number;
  /** Effects a potion has beside those of `brew`: name (`minecraft:speed`), amplifier, ticks. */
  effects?: Array<[id: string, amplifier: number, ticks: number]>;
  /** 1 uncommon, 2 rare, 3 epic, its enchantments counted in: the colour of its name. Missing: common. */
  rarity?: number;
  /** It never wears, and the tooltip says so. */
  unbreakable?: true;
  /** It has no tooltip at all. */
  quiet?: true;
  /** What is in a bundle, the top item first. */
  bundle?: Item[];
  /** A player head's served skin path. */
  skin?: string;
  /** Pattern layers of a banner or shield (as {@link TileData} `banner`), `base` the shield's dye. */
  banner?: { base?: Dye; patterns: Array<[pattern: string, dye: Dye]> };
  /** The name an anvil or the server gave this one (written in italics). */
  name?: Text;
  /** Stands where the item's own name does, not in italics: 26.x's `item_name`, a written book's title. `name` goes before it. */
  title?: Text;
  lore?: Text[];
  /** Enchantments by name with their level, a book's stored ones too. Not those its tooltip hides (`glint` tells of them). */
  ench?: Array<[id: string, level: number]>;
  /** The map's number. */
  map?: number;
  /** A crossbow's loaded projectile. */
  charged?: string;
  /** What a rocket does when it goes off, or the one burst of a star. */
  fireworks?: FireworkBurst[];
  /** How long a rocket flies: the gunpowder in it. Missing: the stack does not say (the game's own rocket has 1). */
  flight?: number;
}

export interface FireworkBurst {
  shape: 'small_ball' | 'large_ball' | 'star' | 'creeper' | 'burst';
  /** 0xRRGGBB, each spark has one of them. */
  colors: number[];
  fade?: number[];
  trail?: true;
  twinkle?: true;
}

// ---- the world ---------------------------------------------------------------------------------------

export interface WorldInfo {
  /** The world's name as the server gives it: `minecraft:overworld`, `minigames:hell`, …; 1.8.9 / 1.12.2 `0`, `-1`, `1`. */
  dimension: string;
  /** The dimension type: `minecraft:overworld`, `minecraft:the_nether`, `minecraft:the_end`, or a server's own. */
  type: string;
  /** The type's registry entry when the server sent it (from 1.16.2 on; else the client's own entry holds). */
  typeData?: Record<string, unknown>;
  minY: number;
  height: number;
  hasSkyLight: boolean;
  hasCeiling: boolean;
  ambientLight: number;
  seaLevel: number;
  /** Seeds the noise that blurs biome borders where COLUMN's biomes are 4×4×4 cells: a 64-bit number, as text. */
  zoomSeed?: string;
  /**
   * The biomes by id, null for an id without one: a biome id in COLUMN is an index here, on every version. `data` is
   * the server's registry entry (1.16.5, 26.x), missing where the client's own holds.
   */
  biomes: Array<{ name: string; data?: Record<string, unknown> } | null>;
}

export function readWorld(r: Reader): WorldInfo { return readJson<WorldInfo>(r); }

// ---- packed cells -------------------------------------------------------------------------------------

/**
 * `n` values with a palette. `bits` 0: all are `palette[0]`. 1, 2, 4, 8: `data` holds palette indices, packed from the
 * low bits of each byte up; an index past the palette means entry 0. 16: `data` holds the values (u16, little
 * endian) and the palette is empty.
 */
export interface Cells {
  bits: number;
  palette: Uint16Array;
  /** A view into the message, `n * bits / 8` bytes. */
  data: Uint8Array;
}

export function readCells(r: Reader, n: number): Cells {
  const bits = r.u8();
  if (bits > 16 || (bits & (bits - 1)) !== 0) throw new Error(`cells of ${bits} bits`);
  const palette = new Uint16Array(r.u16());
  for (let i = 0; i < palette.length; i++) palette[i] = r.u16();
  const bytes = (n * bits) >> 3;
  if (r.pos + bytes > r.end) throw new Error('truncated cells');
  return { bits, palette, data: r.bytes(bytes) };
}

export function cellAt(c: Cells, i: number): number {
  if (c.bits === 0) return c.palette[0];
  if (c.bits === 16) return c.data[i * 2] | (c.data[i * 2 + 1] << 8);
  const at = i * c.bits;
  return c.palette[(c.data[at >> 3] >> (at & 7)) & ((1 << c.bits) - 1)] ?? c.palette[0];
}

/** Writes all `n` values into `out` (from index 0) and returns it. */
export function unpackCells(c: Cells, n: number, out: Uint16Array = new Uint16Array(n)): Uint16Array {
  const { bits, palette, data } = c;
  if (bits === 0) return out.fill(palette[0], 0, n);
  if (bits === 16) {
    for (let i = 0; i < n; i++) out[i] = data[i * 2] | (data[i * 2 + 1] << 8);
    return out;
  }
  const per = 8 / bits, mask = (1 << bits) - 1, last = palette.length, first = palette[0];
  for (let i = 0, k = 0; i < n; k++) {
    let b = data[k];
    for (let j = 0; j < per; j++, i++, b >>= bits) {
      const p = b & mask;
      out[i] = p < last ? palette[p] : first;
    }
  }
  return out;
}

// ---- columns -------------------------------------------------------------------------------------------

/**
 * What a block entity adds to its block's state. A block whose state says everything has none (chests; from 1.13 on
 * also beds and shulker boxes).
 */
export type TileData =
  | SignTile
  /** Pattern layers from the bottom up: `[pattern, dye]`, a pattern as `stripe_bottom` or a server's `ns:name`. `base`: 1.8.9 / 1.12.2 only, later the block says it. */
  | { kind: 'banner'; base?: Dye; patterns: Array<[pattern: string, dye: Dye]> }
  /**
   * `skin`: a player head's served skin path (`skins/<sha>.png`), missing while it is downloaded and for the default
   * skin. `type` and `rot` (0..15, on the floor): 1.8.9 / 1.12.2 only.
   */
  | { kind: 'head'; type?: 'skeleton' | 'wither_skeleton' | 'zombie' | 'player' | 'creeper' | 'dragon'; rot?: number; skin?: string }
  /** 1.12.2. */
  | { kind: 'bed'; color: Dye }
  /** 1.8.9 / 1.12.2 flower pots: the `contents` value of the blockstates file (`rose`, `oak_sapling`, …). */
  | { kind: 'pot'; contents: string }
  /** A decorated pot: the items on its back, left, right and front (`minecraft:brick`: a plain side). */
  | { kind: 'sherds'; sherds: string[] }
  /** Items lying on a campfire (4 places) or a shelf (3 places; `bottom`: aligned to the bottom). */
  | { kind: 'items'; items: Array<Item | null>; bottom?: true }
  /** Suspicious sand or gravel being brushed: the item that shows, and the side (0 down, 1 up, 2 north, 3 south, 4 west, 5 east). */
  | { kind: 'brushed'; item: Item; side: number }
  /** The entity that turns in a spawner or trial spawner. */
  | { kind: 'spawner'; entity: string }
  /** The item a vault shows. */
  | { kind: 'vault'; item: Item }
  /** A beacon's beam is on while `levels` > 0. */
  | { kind: 'beacon'; levels: number }
  /** A block being moved by a piston: its state, where to (side as in `brushed`), 0..1 of the way. `source`: the piston itself. */
  | { kind: 'moving'; state: number; dir: number; extending: boolean; progress: number; source?: true };

/** A sign or hanging sign, the same shape for every version. Before 1.20 only `front`. */
export interface SignTile { kind: 'sign'; front: SignSide; back?: SignSide }
export interface SignSide {
  lines: [Text, Text, Text, Text];
  /** Default `black`. */
  color?: Dye;
  glow?: true;
}

/** A block entity at a world position. */
export interface Tile { x: number; y: number; z: number; data: TileData }

/** How `Biomes.cells` are laid out: one per (x, z); per section one per 4×4×4 cell or one per block. */
export type BiomeMode = 'none' | 'flat' | 'cells' | 'blocks';
const BIOME_MODES: BiomeMode[] = ['none', 'flat', 'cells', 'blocks'];

/**
 * - `flat` (1.8.9, 1.12.2): one entry of 256 values, `x + 16 * z`.
 * - `cells` (1.16.5 .. 26.3): per section 64 values, `x + 4 * (z + 4 * y)` in cells of four blocks.
 * - `blocks` (26.4 on): per section 4096 values in block order.
 */
export interface Biomes { mode: BiomeMode; cells: Cells[] }

/** The number of values in one entry of {@link Biomes.cells}. */
export const BIOME_VALUES: Record<BiomeMode, number> = { none: 0, flat: 256, cells: 64, blocks: 4096 };

export interface Column2 {
  cx: number;
  cz: number;
  /** World y of the bottom section / 16. */
  minSection: number;
  /** Every section of the dimension, bottom up: block states in `x + 16 * (z + 16 * y)` order. */
  sections: Cells[];
  biomes: Biomes;
  tiles: Tile[];
}

/** COLUMN and BIOMES carry their body deflated (raw deflate) when `deflated`: inflate it, then decode. */
export interface PackedColumn { cx: number; cz: number; deflated: boolean; body: Uint8Array }

export function readPackedColumn(r: Reader): PackedColumn {
  return { cx: r.i32(), cz: r.i32(), deflated: r.u8() === 1, body: r.rest() };
}

/** The (inflated) body of a COLUMN. The cells are views into `body`. */
export function decodeColumn2(cx: number, cz: number, body: Uint8Array): Column2 {
  const r = new Reader(body);
  const minSection = (r.u8() << 24) >> 24;
  const n = r.u8();
  const sections: Cells[] = [];
  for (let i = 0; i < n; i++) sections.push(readCells(r, 4096));
  const biomes = readBiomes(r, n);
  const tiles: Tile[] = [];
  for (let k = r.u16(); k > 0; k--) {
    const xz = r.u8(), y = i16(r), len = r.u32();
    tiles.push({ x: cx * 16 + (xz & 15), y, z: cz * 16 + (xz >> 4), data: readJson<TileData>(sub(r, len)) });
  }
  return { cx, cz, minSection, sections, biomes, tiles };
}

/** The (inflated) body of a BIOMES: the column's new biomes. */
export function decodeBiomes(body: Uint8Array): Biomes {
  const r = new Reader(body);
  return readBiomes(r, r.u8());
}

function readBiomes(r: Reader, sections: number): Biomes {
  const mode = BIOME_MODES[r.u8()];
  if (!mode) throw new Error('unknown biome layout');
  const cells: Cells[] = [];
  const n = mode === 'none' ? 0 : mode === 'flat' ? 1 : sections;
  for (let i = 0; i < n; i++) cells.push(readCells(r, BIOME_VALUES[mode]));
  return { mode, cells };
}

/**
 * BORDER replaces the last one, null: none worth a word. A square around `x`, `z`, `size` blocks wide. One that moves was
 * so wide in client tick `at` and goes on evenly from there to `to` within `left` ms. No side is farther from 0 than `max`
 * (the server's `max-world-size`; missing: the game's own limit).
 */
export interface BorderInfo {
  x: number; z: number; size: number; max?: number;
  to?: number; at?: number; left?: number;
  /** How near one may come before the picture gets red: blocks, and the time a moving one needs (26.x: ticks, before: seconds). */
  warnBlocks: number; warnTime: number;
}
export function readBorder(r: Reader): BorderInfo | null { return readJson<BorderInfo | null>(r); }

// ---- changes -------------------------------------------------------------------------------------------

/**
 * The changed blocks of one section: positions `x + 16 * (z + 16 * y)` in it and their new states. A block whose
 * state changes loses its tile. If the new block can have one, a TILES later in the same frame says what it is or
 * that there is none, also for a state the page already has.
 */
export interface SectionChange { cx: number; sy: number; cz: number; at: Uint16Array; states: Uint16Array }

export function readBlocks2(r: Reader): SectionChange[] {
  const out: SectionChange[] = [];
  for (let s = r.u16(); s > 0; s--) {
    const cx = r.i32(), sy = (r.u8() << 24) >> 24, cz = r.i32(), n = r.u16();
    const at = new Uint16Array(n), states = new Uint16Array(n);
    for (let i = 0; i < n; i++) { at[i] = r.u16(); states[i] = r.u16(); }
    out.push({ cx, sy, cz, at, states });
  }
  return out;
}

/** Changed tiles; `data` null: the block has none any more. */
export function readTiles(r: Reader): Array<{ x: number; y: number; z: number; data: TileData | null }> {
  const out: Array<{ x: number; y: number; z: number; data: TileData | null }> = [];
  for (let n = r.u16(); n > 0; n--) {
    const x = r.i32(), y = i16(r), z = r.i32(), len = r.u32();
    out.push({ x, y, z, data: len ? readJson<TileData>(sub(r, len)) : null });
  }
  return out;
}

/** Every block being broken now, with its stage 0..9. Replaces the last list. */
export function readCracks2(r: Reader): Array<{ x: number; y: number; z: number; stage: number }> {
  const out: Array<{ x: number; y: number; z: number; stage: number }> = [];
  for (let n = r.u16(); n > 0; n--) out.push({ x: r.i32(), y: i16(r), z: r.i32(), stage: r.u8() });
  return out;
}

/**
 * Block events (vanilla's `triggerEvent(a, b)` on the block that is there before this frame's BLOCKS2): a piston
 * (a 0 extends, 1 retracts, 2 drops; b its side), a bell rung (a 1, b the side), a note, a spawner, an end gateway.
 * Lids are in LIDS.
 */
export function readBlockEvents(r: Reader): Array<{ x: number; y: number; z: number; a: number; b: number }> {
  const out: Array<{ x: number; y: number; z: number; a: number; b: number }> = [];
  for (let n = r.u16(); n > 0; n--) out.push({ x: r.i32(), y: i16(r), z: r.i32(), a: r.u8(), b: r.u8() });
  return out;
}

/** Chests, ender chests and shulker boxes: open while `viewers` > 0. */
export function readLids(r: Reader): Array<{ x: number; y: number; z: number; viewers: number }> {
  const out: Array<{ x: number; y: number; z: number; viewers: number }> = [];
  for (let n = r.u16(); n > 0; n--) out.push({ x: r.i32(), y: i16(r), z: r.i32(), viewers: r.u8() });
  return out;
}

// ---- effects: one-offs, none of them in a snapshot, all dropped by a seek -----------------------------------

/** Particles the server spreads (`ClientboundLevelParticlesPacket`). */
export interface Spray {
  /** Without `minecraft:`, the name of 1.13 and later on every version (`ParticlesFile.particles`). */
  name: string;
  x: number; y: number; z: number;
  spread: [x: number, y: number, z: number];
  speed: [x: number, y: number, z: number];
  /** 0: a single one at the place itself, that flies `spread · speed`. */
  count: number;
  /**
   * 0: place and speed of each by the bell curve (`gauss · spread`, `gauss · speed`). 1: the place evenly between 0 and
   * `spread`, the speed as it is. 2: the speed evenly between 0 and `speed` as well.
   */
  even: number;
  data: SprayData;
}

/** What a kind of particle needs besides. Colours 0xRRGGBB. */
export interface SprayData {
  /** `block`, `block_marker`, `falling_dust`, `dust_pillar`, `block_crumble`: a state id. */
  block?: number;
  /** `item`: what the crumbs are of. */
  item?: Item;
  /** `dust`, `entity_effect`, `tinted_leaves`, `flash`, `trail`, `effect`, …; with `alpha` 0..1 when not whole. */
  color?: number;
  alpha?: number;
  /** `dust_color_transition`: from `color` to this one. */
  to?: number;
  scale?: number;
  /** `effect`, `instant_effect`, `dragon_breath`. */
  power?: number;
  /** `sculk_charge`. */
  roll?: number;
  /** `shriek`: ticks until it begins. */
  delay?: number;
  /** `vibration`, `trail`: where to, in so many ticks; `vibration` to an entity: `entity`. */
  target?: [x: number, y: number, z: number];
  entity?: number;
  ticks?: number;
}

export function readParticles2(r: Reader): Spray[] {
  const out: Spray[] = [];
  for (let n = r.u16(); n > 0; n--) {
    const name = r.str(), x = r.f64(), y = r.f64(), z = r.f64();
    const spread: Spray['spread'] = [r.f32(), r.f32(), r.f32()], speed: Spray['speed'] = [r.f32(), r.f32(), r.f32()];
    const count = r.u16(), even = r.u8(), len = r.u16();
    out.push({ name, x, y, z, spread, speed, count, even, data: len ? readJson<SprayData>(sub(r, len)) : {} });
  }
  return out;
}

/** The game's level events (`LevelRenderer.levelEvent`), by the version's numbers: 2001 breaks a block (`data`: its state), 2002 a potion, … */
export function readWorldEvents(r: Reader): Array<{ x: number; y: number; z: number; event: number; data: number }> {
  const out: Array<{ x: number; y: number; z: number; event: number; data: number }> = [];
  for (let n = r.u16(); n > 0; n--) out.push({ x: r.i32(), y: i16(r), z: r.i32(), event: r.i32(), data: r.i32() });
  return out;
}

/** An explosion. */
export interface Blast {
  x: number; y: number; z: number;
  radius: number;
  /** How many blocks it broke. */
  blocks: number;
  /** The particle it begins with (`explosion_emitter`, `explosion`, `gust_emitter_large`, …), '' without one. */
  particle: string;
  /** The broken blocks seen from the middle, three numbers each; empty where the server does not say (26.x). */
  offsets: Int8Array;
}

export function readBlast(r: Reader): Blast {
  const x = r.f64(), y = r.f64(), z = r.f64(), radius = r.f32(), blocks = r.u16(), particle = r.str(), n = r.u16();
  const b = r.bytes(n * 3);
  return { x, y, z, radius, blocks, particle, offsets: new Int8Array(b.buffer, b.byteOffset, b.length) };
}

// ---- entities ------------------------------------------------------------------------------------------

/** An entity appears. Again under an id the page has: a new entity, nothing of the old one stays. */
export interface Spawn2 {
  id: number;
  /** `KIND` of protocol.ts. */
  kind: number;
  /** `minecraft:zombie`; 1.8.9: its entity list name (`PigZombie`), `player`, `XPOrb`, `Painting`. */
  type: string;
  /** With dashes. A player's key in the tab list. */
  uuid: string;
  x: number; y: number; z: number;
  yaw: number; pitch: number; headYaw: number;
  width: number; height: number;
  /** The spawn packet's data: a falling block's state, a hanging entity's side, an orb's value, … */
  data: number;
}

export function readSpawn2(r: Reader): Spawn2 {
  const id = r.u32(), kind = r.u8(), type = r.str();
  const hex = Array.from(r.bytes(16), (b) => b.toString(16).padStart(2, '0')).join('');
  return {
    id, kind, type,
    uuid: `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`,
    x: r.f64(), y: r.f64(), z: r.f64(), yaw: r.f32(), pitch: r.f32(), headYaw: r.f32(),
    width: r.f32(), height: r.f32(), data: r.i32(),
  };
}

/**
 * An entity's metadata by name, the same names for every version (docs/protocol.md): only the fields that are not the
 * type's default. A META holds the fields that changed; null: back to the default.
 */
export interface EntityMeta {
  /** A player's profile name (its styled name: TABLIST and TEAMS). */
  name?: string;
  custom_name?: Text;
  custom_name_visible?: boolean;
  /** `standing` (default), `fall_flying`, `sleeping`, `swimming`, `spin_attack`, `sneaking`, … (from 1.14 on). */
  pose?: string;
  baby?: boolean;
  health?: number;
  /** A registry name (`minecraft:ashen`) or the version's number. */
  variant?: string | number;
  /** The stack of a dropped item, an item frame, a thrown item, … */
  item?: Item;
  /** The entity (or SELF) that holds its leash. */
  leash_holder?: number;
  /** Its place on what it rides: 1 for the second rider. */
  seat?: number;
  /** The bed it lies in. */
  sleeping_pos?: [x: number, y: number, z: number];
  [field: string]: unknown;
}

/** META: fold `patch` into the entity's metadata with {@link mergePatch}. */
export function readMeta(r: Reader): { id: number; patch: Patch } { return { id: r.u32(), patch: readJson<Patch>(r) }; }

/** All of an entity's equipment; what is missing is empty. Replaces the last one. */
export interface Equipment { main?: Item; off?: Item; feet?: Item; legs?: Item; chest?: Item; head?: Item; body?: Item; saddle?: Item }
export function readEquip2(r: Reader): { id: number; equipment: Equipment } { return { id: r.u32(), equipment: readJson<Equipment>(r) }; }

// ---- the bot and its panels ------------------------------------------------------------------------------

export interface Status {
  health: number; maxHealth: number; absorption: number;
  food: number; saturation: number;
  xpLevel: number; xpProgress: number;
  /** Armour points. */
  armour: number;
  /** Ticks of air, negative while drowning. */
  air: number; maxAir: number;
  /** Ticks spent in powder snow; 140: frozen. */
  frozen: number;
  /** 0 survival, 1 creative, 2 adventure, 3 spectator. */
  gameMode: number;
  hardcore: boolean;
  /** Of the living vehicle, 0 without one. */
  vehicleHealth: number; vehicleMaxHealth: number;
  /** The jump bar 0..1, negative without one. */
  jump: number;
}

export function readStatus(r: Reader): Status {
  return {
    health: r.f32(), maxHealth: r.f32(), absorption: r.f32(), food: r.u8(), saturation: r.f32(),
    xpLevel: r.i32(), xpProgress: r.f32(), armour: r.u8(), air: i16(r), maxAir: i16(r), frozen: r.u16(),
    gameMode: r.u8(), hardcore: r.u8() !== 0, vehicleHealth: r.f32(), vehicleMaxHealth: r.f32(), jump: r.f32(),
  };
}

/**
 * INVENTORY2, WINDOW, EFFECTS, TABLIST, TEAMS, SCORES, BOSSBARS and COOLDOWNS hold what changed of the types below.
 * Keep one state per type and fold each message in: `state = mergePatch(state, readPatch(r), TABLES[type])`.
 *
 * A field replaces the one before, null removes it. In a field that is a table (`TABLES`) each entry replaces its
 * own, null removes it. `clear: true` forgets the state first; every connection and every new session begins with
 * it. The payload null (WINDOW: closed) makes the state null. A RESET does not touch these.
 */
export type Patch = ({ clear?: true } & Record<string, unknown>) | null;

export function readPatch(r: Reader): Patch { return readJson<Patch>(r); }

export const TABLES: Record<number, readonly string[]> = {
  [S2.INVENTORY2]: ['slots'], [S2.WINDOW]: ['slots', 'props'], [S2.EFFECTS]: ['effects'], [S2.TABLIST]: ['players'],
  [S2.TEAMS]: ['teams', 'members'], [S2.SCORES]: ['list', 'below'], [S2.BOSSBARS]: ['bars'], [S2.COOLDOWNS]: ['items'],
  [S2.META]: [],
};

/** The state after `patch`. Changes `state` in place when it can. */
export function mergePatch<T extends object>(state: T | null, patch: Patch, tables: readonly string[]): T | null {
  if (patch === null) return null;
  const s: Record<string, unknown> = state && !patch.clear ? (state as Record<string, unknown>) : {};
  for (const [k, v] of Object.entries(patch)) {
    if (k === 'clear') continue;
    if (v === null) delete s[k];
    else if (tables.includes(k)) {
      const table = (s[k] ??= {}) as Record<string, unknown>;
      for (const [row, cell] of Object.entries(v as Record<string, unknown>)) {
        if (cell === null) delete table[row]; else table[row] = cell;
      }
    } else s[k] = v;
  }
  return s as T;
}

/** The bot's own inventory (window 0). Slots by number: 0 crafting result, 1-4 grid, 5-8 helmet .. boots, 9-35, 36-44 hotbar, 45 off hand. */
export interface Inventory { held?: number; slots?: Record<string, Item>; cursor?: Item }

/** The open window, null: none. */
export interface WindowState {
  id: number;
  /** `minecraft:generic_9x3`, `minecraft:anvil`, …: the names of 1.14 and later on every version (a mount: `minecraft:horse`). */
  kind: string;
  title?: Text;
  /** The window's own slots, then the 36 of the inventory. */
  size: number;
  slots?: Record<string, Item>;
  /** Furnace progress, enchantment levels, … by property number. */
  props?: Record<string, number>;
  /** A villager's trades. */
  offers?: Offer[];
}

export interface Offer {
  /** What it costs now, demand and reputation counted in, and the second thing it costs. */
  buy?: Item;
  buy2?: Item;
  sell?: Item;
  /** Sold out. */
  out?: true;
}

/** By effect id (`minecraft:speed`). `until`: the client tick (POSE) it ends at, missing: it does not. */
export interface Effects { effects?: Record<string, { amp?: number; until?: number; ambient?: true; hidden?: true }> }

export interface TabList {
  /** By UUID. */
  players?: Record<string, TabPlayer>;
  header?: Text;
  footer?: Text;
}
export interface TabPlayer {
  name: string;
  /** Instead of the name with its team's prefix and suffix. */
  display?: Text;
  /** 5 best .. 1, 0 no answer yet. */
  bars?: number;
  mode?: number;
  /** From 1.21.2 on: higher first. */
  order?: number;
  /** Not in the list, but its entity may be around. Not sent today: the bot leaves out who is not listed. */
  hidden?: true;
  /** Served skin path for the face. */
  skin?: string;
  /** The head is drawn without its second layer. */
  hatless?: true;
}

export interface Teams {
  /** By team name. */
  teams?: Record<string, Team>;
  /** Player name or entity UUID → team name. */
  members?: Record<string, string>;
}
export interface Team {
  prefix?: Text;
  suffix?: Text;
  /** `red`, `dark_blue`, …; missing: none. */
  color?: string;
  /** `always` (default), `never`, `hideForOtherTeams`, `hideForOwnTeam`. */
  nametag?: string;
  /** Members see each other when invisible. */
  seeInvisible?: true;
}

export interface Scores {
  /** At most 15 lines, the first on top. */
  sidebar?: { title: Text; lines: Array<{ text: Text; score?: Text }> };
  /** The number (or styled value) after a name in the tab list; `listHearts`: draw it as hearts. */
  list?: Record<string, Text | number>;
  listHearts?: true;
  /** Below the name tag: the value by player name, and the title behind it. */
  below?: Record<string, Text | number>;
  belowTitle?: Text;
}

/** By UUID, in the order they came (`at`). 1.8.9: the wither's or dragon's. */
export interface BossBars { bars?: Record<string, BossBar> }
export interface BossBar {
  title: Text;
  /** 0..1. */
  progress: number;
  /** `pink`, `blue`, `red`, `green`, `yellow`, `purple`, `white`. */
  color?: string;
  /** Notches: 6, 10, 12 or 20. */
  notches?: number;
  darken?: true;
  fog?: true;
  at: number;
}

/** By item id or cooldown group: client ticks. */
export interface Cooldowns { items?: Record<string, { from: number; until: number }> }

/** TITLE replaces the last one, null: none. The times are client ticks: it fades in from `at` on, stays, fades out. */
export interface Title { title?: Text; subtitle?: Text; at: number; fadeIn: number; stay: number; fadeOut: number }
export function readTitle(r: Reader): Title | null { return readJson<Title | null>(r); }

/** ACTIONBAR replaces the last one, null: none. Shown for 60 client ticks from `at` on. */
export interface ActionBar { text: Text; at: number }
export function readActionBar(r: Reader): ActionBar | null { return readJson<ActionBar | null>(r); }

/** CHAT: new lines. The page keeps the last `CHAT_LINES`; `clear`: it forgets the older ones first. */
export interface Chat { clear?: true; lines: ChatLine[] }
export interface ChatLine {
  /** As it is shown, the sender decorated in. */
  text: Text;
  /** Client tick it came at. */
  at: number;
}
export const CHAT_LINES = 100;
export function readChat(r: Reader): Chat { return readJson<Chat>(r); }

function i16(r: Reader): number { return (r.u16() << 16) >> 16; }

/**
 * Whether the message has `bytes` more. A binary message may get longer at its end in a later release: ask this before
 * each field that was added to one, older recordings end before it (`more(r, 4) ? r.f32() : undefined`). The reader
 * itself does not stop there, it would go on into the next message of the frame.
 */
export function more(r: Reader, bytes: number): boolean { return r.pos + bytes <= r.end; }

/** A reader over the next `n` bytes; `r` goes on after them. */
function sub(r: Reader, n: number): Reader {
  if (r.pos + n > r.end) throw new Error('truncated message');
  const part = new Reader(r.buf, r.pos, r.pos + n);
  r.pos += n;
  return part;
}
