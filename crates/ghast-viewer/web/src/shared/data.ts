/**
 * The files the bot builds from the client jar of the session's own version (`src/assets` in Rust writes
 * them, `src/assets/data.rs` holds the same types). Types and the constants of the binary table, no code:
 * both threads read them.
 *
 * `HELLO.assets` names a manifest, the manifest names the files. These are served below `v2/` under
 * content-hashed names, so a file never changes and may be cached for good.
 *
 * Conventions: names are registry names and paths without `minecraft:`; colours are 0xRRGGBB; model
 * coordinates are 0..16 per block (they may lie outside); an optional field is left out when it has the
 * default its comment names.
 */

export type Vec3 = [number, number, number];
export type Dir = 'down' | 'up' | 'north' | 'south' | 'west' | 'east';

/** `HELLO.assets`: the data set of the session's version. */
export interface AssetRef {
  /** The asset version: `1.8.9`, `1.12.2`, `1.16.5`, `26.1.2`, `26.2`, `26.3` or `26.4.1`. */
  id: string;
  /**
   * Path of the {@link AssetManifest}, relative to the page: `v2/<id>.json`. The name is known before the
   * files are: the first request downloads the jar and builds the set (seconds, or as long as the download
   * takes), then it answers. 503 with `{error: string}` when there is no jar to build from: tell the user, and
   * ask again later.
   */
  manifest: string;
}

/**
 * `legacy` (1.8.9, 1.12.2): a state id is `id << 4 | meta`, neighbours decide part of the look (see
 * {@link LegacyBlocks}). `classic` (1.16.5) and `modern` (26.x): palette ids, a state says everything.
 */
export type Family = 'legacy' | 'classic' | 'modern';

export interface AssetManifest {
  /** Raised when a file's layout changes. */
  format: 1;
  id: string;
  family: Family;
  /**
   * Set when the version's own jar could not be had: the related version whose jar stands in. Blocks that jar
   * does not know have the missing model.
   */
  jar?: string;
  /** Names below `v2/`. More packs (items, entities, gui, font, particles, …) are added here. */
  files: {
    /** {@link BlocksFile}, JSON. */
    blocks: string;
    /** The state table, binary: {@link STATES_LAYOUT}. */
    states: string;
    /** The block textures, binary: see {@link BlockTexture}. */
    blockPack: string;
    /** {@link BiomesFile}, JSON. */
    biomes: string;
    /**
     * Binary: the colour maps `grass`, `foliage`, `dryFoliage`, each 256 rows of 256 RGB triplets (the last one
     * is black before 26.x: no block needs it).
     */
    colormaps: string;
    /**
     * Entities (entity-data.ts): `EntitiesFile`, JSON, and its textures, runs of PNG files (`ENTITY_PACKS`). Not there
     * for 1.8.9 to 1.16.5 when the jar is not the original one.
     */
    entities?: string;
    entityPack?: string;
    equipmentPack?: string;
    blockEntityPack?: string;
    paintingPack?: string;
    /** Items (item-data.ts): `ItemsFile`, JSON, and the pixels of its textures, laid out like `blockPack`. */
    items?: string;
    itemPack?: string;
    /** The screen (gui-data.ts): `GuiFile`, JSON; PNG pictures with sprites; packs of PNG files. */
    gui?: string;
    guiHud?: string;
    guiContainer?: string;
    guiMap?: string;
    skyPack?: string;
    screenPack?: string;
    /** `FontFile`, JSON, and its picture, PNG. Before 26.x also the unicode pages. */
    font?: string;
    fontImage?: string;
    unicodeSizes?: string;
    unicodePack?: string;
    unicodeHanPack?: string;
    unicodeRestPack?: string;
    /** `LangFile`, JSON. */
    lang?: string;
    /** `ParticlesFile`, JSON, and its picture, PNG. */
    particles?: string;
    particleAtlas?: string;
  };
}

// ---- blocks ------------------------------------------------------------------------------------------

export interface BlocksFile {
  /** Index 0 is the missing texture (magenta and black). */
  textures: BlockTexture[];
  /** Index 0 is the missing model (a full cube of texture 0). */
  models: BlockModel[];
  /** The distinct (model, rotation) pairs the visuals use. */
  refs: ModelRef[];
  /** Index 0 draws nothing, index 1 is the missing model. A state's visual is in the state table. */
  visuals: Visual[];
  /** In order of `first`; together they cover every state id that exists. */
  blocks: BlockInfo[];
  /** The distinct block state properties: name and values, in palette order. */
  properties: Array<[name: string, values: string[]]>;
  /**
   * Side shapes: 16 rows of 16 bits, a set bit is a covered part of the side. Rows are z on the down and up
   * sides and y on the others, bits are x, or z on the west and east sides. The first three have a meaning of
   * their own: 0 no shape at all, 1 the whole side, 2 a face that is never drawn.
   */
  sides: number[][];
  /**
   * The six sides of a state as indices into `sides`, in the order down, up, north, south, west, east; the
   * state table's `own` and `cover` point here.
   *
   * A model face of state A with `cull` d (turned with the variant) is hidden by the neighbour B in that
   * direction when one of these holds, o being the opposite of d:
   * - the group of A on side d is not 0 and equal to the group of B on side o (`groupSets`);
   * - own[d] of A is 2, or cover[o] of B is 1;
   * - neither of the two is 0, and every bit of own[d] is also set in cover[o].
   *
   * Light going from A to B loses max(1, the dampening of B); sky light of 15 going down loses nothing where
   * that is 0. From 1.14 on nothing passes when cover[d] of A and cover[o] of B fill the side together; count
   * the cover of a state without `StateFlag.ShapeLight` as 0.
   */
  sideSets: number[][];
  /**
   * Per side 0, or the number of a group of states that hide the faces between them although they do not cover
   * them (glass, ice, panes, …); the state table's `groups` points here. Index 0 is no group on any side.
   */
  groupSets: number[][];
  /**
   * Outlines: boxes `x0, y0, z0, x1, y1, z1` (0..16) back to back; the state table's `outline` points here.
   * Index 0 is empty, index 1 the full cube.
   */
  shapes: number[][];
  /** Texture indices of the fluids. */
  fluids: { water: FluidTextures; lava: FluidTextures };
  /** Texture indices of the ten dig cracks. */
  destroy: number[];
  /** Only in the `legacy` family. */
  legacy?: LegacyBlocks;
}

/** How a texture's alpha is drawn: 0 opaque, 1 cut out (tested), 2 blended. */
export type AlphaClass = 0 | 1 | 2;

/**
 * A square block texture. Its pixels are in the block pack from byte `at` on: raw RGBA (sRGB, straight
 * alpha, rows from the top), for each frame of the strip its whole mip chain (`size`², (`size`/2)², … 1²).
 * One chain is `4 * (size² + … + 1)` bytes, frame `f` starts at `at + f * chain`.
 *
 * The mip chains are the version's own: a cut-out texture keeps its coverage with distance in 26.x, and
 * loses faint texels as the older versions do.
 */
export interface BlockTexture {
  /** Path below `textures/`: `block/stone` (`blocks/stone` in the legacy family). */
  name: string;
  /** Texels per side: 16, 32 or 64. */
  size: number;
  at: number;
  /** Frames in the pack (default 1). */
  count?: number;
  /** The animation as (frame in the pack, client ticks), played in a loop; absent: frame 0 stays. */
  frames?: Array<[frame: number, ticks: number]>;
  /** Blend each frame into the next one over its ticks. */
  interpolate?: true;
  /** Of the whole texture (default 0). For a model face see {@link BlockFace.layer}. */
  alpha?: AlphaClass;
  /** How the mipmaps were made (default `mean`), for information. */
  mip?: 'cutout' | 'strict_cutout' | 'dark_cutout' | 'legacy';
}

export interface FluidTextures {
  still: number;
  flow: number;
  /** Drawn on a side against glass and other half-transparent blocks (water, from 1.12.2 on). */
  overlay?: number;
}

/** A resolved model: parents, texture variables and default UVs are worked out. */
export interface BlockModel {
  /** Ambient occlusion (default true). */
  ao?: false;
  /** Texture of break, dig and step particles. */
  particle?: number;
  elements: BlockElement[];
}

export interface BlockElement {
  from: Vec3;
  to: Vec3;
  rot?: ElementRotation;
  /** `false`: no shading by direction (before 26.3); every face as bright as one that looks up. */
  shade?: false;
  /** From 26.3 on: shade every face as if it looked this way. */
  shadeAs?: Dir;
  /** Light the element gives itself, 0..15 (default 0): the drawn block and sky light are at least this. */
  glow?: number;
  faces: Partial<Record<Dir, BlockFace>>;
}

/**
 * Turns the element's corners about `origin`: by `angles[0]` about x, then `angles[1]` about y, then
 * `angles[2]` about z (degrees, right-handed; a rotation about one axis leaves the other two at 0).
 * `rescale`: before that, each axis of the element is stretched about `origin` by 1 / (the largest
 * component of its unit vector after the turn), so that a turned plane still spans the block.
 */
export interface ElementRotation { origin: Vec3; angles: Vec3; rescale?: true }

export interface BlockFace {
  /** `u0, v0, u1, v1` in 0..16 of the texture, never left out; u0 > u1 or v0 > v1 mirrors. */
  uv: [number, number, number, number];
  /** Texture index. */
  tex: number;
  /** Turns the texture on the face, clockwise (default 0). */
  rot?: 90 | 180 | 270;
  /** Hidden when the neighbour in this direction covers the face (before the variant's rotation). */
  cull?: Dir;
  /** Index into {@link BlockInfo.tint}. */
  tint?: number;
  /** From the texels inside `uv`, all frames (default 0). {@link BlockInfo.layer} goes before it. */
  layer?: AlphaClass;
}

/**
 * A model as a blockstates file places it: turned about the block's middle by `x`, then `y`, then `z`
 * degrees, all three clockwise seen against the axis (the right-handed angle is -x, -y, -z): x 90 turns
 * north to down, y 90 north to east, z 90 up to east. `uvlock` keeps the texture aligned with the world.
 */
export interface ModelRef { model: number; x?: 90 | 180 | 270; y?: 90 | 180 | 270; z?: 90 | 180 | 270; uvlock?: true }

/**
 * What a state draws: parts that are all drawn, each either one ref (an index into `refs`) or a weighted
 * choice by position, `[ref, weight][]`. A variant has one part, a multipart block one per matching case.
 *
 * The choice walks the list, taking each weight off `n`, until it goes below 0. With T the sum of the
 * weights and `seed(x, y, z)`: h = (x * 3129871 as i32) ^ z * 116129781 ^ y, h = h * h * 42317861 + h * 11
 * (all wrapping i64), and from 1.16.5 on >> 16 at the end:
 * - 1.8.9, 1.12.2: n = abs((seed as i32) >> 16) % T (a `multipart` block adds 1 to the seed for each part);
 * - 1.16.5: n = abs(nextLong() as i32) % T of a java.util.Random made from the seed;
 * - 26.x: n = nextInt(T) of that generator.
 *
 * From 1.16.5 on a `multipart` block first draws one nextLong and starts the generator again from it for
 * every part.
 */
export type Visual = Array<number | Array<[ref: number, weight: number]>>;

/**
 * Colour rule of a tint index. By the biomes around: `grass`, `grass_block` (grass, but its particles are
 * not tinted), `double_plant` (grass at the lower half's position), `foliage`, `dry_foliage`, `water`. By
 * the state's properties: `redstone` (`power`; with p = power / 15: red p * 0.6 + 0.4, but 0.3 for power 0,
 * green p² * 0.7 - 0.5, blue p² * 0.6 - 0.7, not below 0), `stem` (`age`: red age * 32, green 255 - age * 8,
 * blue age * 4). A number is the colour itself, null no tint. The legacy family has numbers for the last two.
 */
export type TintRule = 'grass' | 'grass_block' | 'double_plant' | 'foliage' | 'dry_foliage' | 'water' | 'redstone' | 'stem' | number | null;

/**
 * A block type, or in the legacy family a run of metadata values of one: a block whose facts differ by
 * metadata (leaves of several woods) has several entries with the same name.
 */
export interface BlockInfo {
  /** Registry name. */
  name: string;
  /** First state id and number of ids. */
  first: number;
  count: number;
  /**
   * The state's properties as indices into `properties`, the slowest first: with `i = state - first`, the
   * last one has the value `i % n` (n: its number of values), the one before it `floor(i / n) % n2`, and so
   * on. Absent without properties and in the legacy family.
   */
  props?: number[];
  /** By tint index. */
  tint?: TintRule[];
  /**
   * Shifted by position: at most this much horizontally and, downwards, vertically (blocks). With
   * s = seed(x, 0, z) (see {@link Visual}; the versions before 1.16.5 shift it by 16 here, and 1.8.9 takes
   * the real y): dx = clamp(((s & 15) / 15 - 0.5) * 0.5, -h, h), dz the same with s >> 8,
   * dy = ((s >> 4 & 15) / 15 - 1) * v.
   */
  offset?: [h: number, v: number];
  /**
   * Drawn in this layer whatever its faces say: 0 solid, 1 cut out, 2 blended, 3 cut out from the full-size
   * texture without mipmaps (only the versions before 26.x choose by block).
   */
  layer?: 0 | 1 | 2 | 3;
  /** The visuals come from a multipart file (this changes the random choice, see {@link Visual}). */
  multipart?: true;
  /** The block is this fluid: drawn by the fluid mesher (waterlogged states: see `fluid` of the state table). */
  fluid?: 'water' | 'lava';
  /** Drawn by the entity renderer: all of it when the models of its visual have no elements, else what moves on it. */
  entity?: EntityDrawn;
}

/**
 * Blocks that need the entity renderer; the state's properties and the block entity say the rest. Signs are
 * whole models from 26.2 on, only their text is left (and beds are not listed any more).
 */
export type EntityDrawn =
  | 'chest' | 'sign' | 'hanging_sign' | 'bed' | 'banner' | 'head' | 'shulker_box' | 'conduit' | 'decorated_pot'
  | 'copper_golem_statue' | 'end_portal' | 'end_gateway' | 'moving_piston' | 'bell' | 'enchanting_table' | 'lectern'
  | 'beacon' | 'campfire' | 'shelf' | 'spawner' | 'trial_spawner' | 'vault' | 'brushable';

/**
 * 1.8.9 and 1.12.2: the blockstates files with their keys, so that the page can pick another key of the same
 * file when neighbours change a property (fences, stairs, doors, …).
 *
 * A key is `prop=value,…` with the names sorted, or `normal`. For a multipart file (1.12.2) it holds just the
 * properties the file's conditions read.
 */
export interface LegacyBlocks {
  /** File name → key → visual. */
  files: Record<string, Record<string, number>>;
  /** State id → the file and key without neighbours; the state table holds the same visual. */
  states: Record<string, [file: string, key: string]>;
}

// ---- states ------------------------------------------------------------------------------------------

/**
 * The state table: little endian, a header of 16 bytes (u32 magic, u32 format = 1, u32 number of states n,
 * u32 0), then these arrays of n entries back to back: `u16`, `u8`, `u16More`. Every u16 array is aligned (the
 * u8 arrays come in pairs). What is added goes to the end, so that a page that does not know it reads the rest.
 */
export const STATES_LAYOUT = {
  magic: 0x54535647, // 'GVST'
  format: 1,
  header: 16,
  u16: ['visual', 'own', 'cover', 'groups', 'outline', 'flags'],
  u8: ['light', 'fluid'],
  u16More: ['camera'],
} as const;

/** The state table as typed arrays over the file (see {@link STATES_LAYOUT}). */
export interface StateTable {
  count: number;
  /** Index into `visuals`. */
  visual: Uint16Array;
  /** Index into `sideSets`: what a neighbour must cover to hide the state's own faces. */
  own: Uint16Array;
  /** Index into `sideSets`: what the state covers of its neighbours' faces, and stops of the light. */
  cover: Uint16Array;
  /** Index into `groupSets`. */
  groups: Uint16Array;
  /** Index into `shapes`: the outline of the block in the crosshair (to be shifted by the block's `offset`). */
  outline: Uint16Array;
  /** {@link StateFlag} bits. */
  flags: Uint16Array;
  /** Emitted light << 4 | light lost when passing through (0..15). */
  light: Uint8Array;
  /** The fluid in the block, 0 for none: 1 water or 2 lava << 5 | falling << 4 | amount 1..8. */
  fluid: Uint8Array;
  /**
   * Index into `shapes`: what stops the third-person camera (to be shifted by the block's `offset`). Boxes of
   * walls and gates are 24 high. Nothing for glass, panes, bars, powder snow, and for scaffolding, whose shape
   * depends on where the player stands. The legacy family's camera stops at the outline.
   */
  camera?: Uint16Array;
}

/** Bits of {@link StateTable.flags}. */
export const StateFlag = {
  Air: 1,
  /** A full opaque cube: hides what is behind it, closes a section for the visibility graph. */
  Opaque: 2,
  /** Ambient occlusion: its shade is 0.2 instead of 1. */
  Dark: 4,
  /** Ambient occlusion looks past it to the corner behind (vanilla's light permeable / translucent). */
  Permeable: 8,
  /** The collision shape is the full cube: a flat face inside the block takes the light in front of the block. */
  FullCollision: 16,
  /** Its covering sides stop light too, not only the amount in `light`. */
  ShapeLight: 32,
  /** Always drawn at full light (magma). */
  Emissive: 64,
  /** Rain and snow stop here. */
  StopsRain: 128,
  /**
   * Legacy family: drawn with the brightest light among the cell above and the four beside it instead of its
   * own (slabs, stairs, farmland and everything light passes through).
   */
  NeighbourLight: 256,
  /**
   * Vanilla's `isSolid`, not the same as opaque or full (fences, glass, cobwebs are solid, plants and water
   * are not): the corner of a fluid does not sink next to it.
   */
  Solid: 512,
} as const;

// ---- biomes ------------------------------------------------------------------------------------------

export interface BiomesFile {
  /** The version's own biomes. The ids of 26.x (and of servers with their own registry) come with the session. */
  biomes: Biome[];
}

/**
 * Grass, foliage and dry foliage come from the colour map when the biome names no colour: with
 * t = clamp(temperature, 0, 1) and d = clamp(downfall, 0, 1) * t, column (1 - t) * 255, row (1 - d) * 255,
 * both rounded down. The legacy family takes (y - 64) / 600 off the temperature above y 64 (and a little noise).
 */
export interface Biome {
  name: string;
  /** The numeric id, in versions where it is fixed. */
  id?: number;
  temperature: number;
  downfall: number;
  /** Rain or snow falls (default true). */
  precipitation?: false;
  grass?: number;
  foliage?: number;
  dryFoliage?: number;
  /** Changes the grass colour afterwards: by noise (`swamp`) or towards a dark green (`dark_forest`). */
  grassModifier?: 'swamp' | 'dark_forest';
  /** Water colour (before 1.13 a factor on the blue texture, white by default). */
  water: number;
  /**
   * The biome's look as the jar gives it. 26.x: its `visual/…` attributes, keys without that prefix
   * (`sky_color`, `fog_color`, `water_fog_color`, …), a value or `{modifier, argument}`. 1.16.5: `sky_color`,
   * `fog_color`, `water_fog_color` as `#rrggbb`. Absent before.
   */
  visual?: Record<string, unknown>;
}
