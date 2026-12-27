/**
 * How the entities of the session's version look: the files `entities` and the `…Pack`s below of the manifest
 * (data.ts). `src/assets/entities` in Rust makes them from the client jar, `src/assets/entities/data.rs` holds
 * the same types. Types and constants only.
 *
 * Every version speaks the same words here: names of models, parts, extras and textures' conditions are those
 * of 26.x, also where the older clients call things otherwise or build them in code. Only names of entities,
 * variants and textures are the version's own.
 *
 * Units: lengths are pixels (1/16 block) and angles radians, in the space of the client's models, where y looks
 * DOWN and a mob faces -z (north). A living entity's model is put into the world by
 * translate(feet) · rotateY(180° - body yaw) · scale(-1, -1, 1) · scale(`EntityLook.scale`) · translate(0, -1.501, 0),
 * the last one in blocks. An optional field is left out when it has the default its comment names.
 */

import type { AlphaClass, EntityDrawn, Vec3 } from './data.js';

export interface EntitiesFile {
  textures: EntityTexture[];
  trees: PartTree[];
  /**
   * Every model layer by name, as an index into `trees`: `cow#main`, `cow_baby#main`, `pig#saddle`,
   * `boat/oak#main`, `zombie#helmet`, `chest#main`, `standing_banner#flag`, … Entities and blocks name the
   * ones they use themselves; this list is for the rest (heads on armour stands, held shields, …).
   */
  layers: Record<string, number>;
  /**
   * By the name in SPAWN without `minecraft:` (1.8.9: the entity list name, `PigZombie`), players as `player`
   * and `player_slim`.
   */
  entities: Record<string, EntityLook>;
  /** Blocks the entity renderer draws, by {@link BlockInfo.entity} (data.ts). */
  blocks: Partial<Record<EntityDrawn, BlockLook>>;
  /** The models' classes: what moves the parts, see {@link ModelUse.pose}. */
  poses: Record<string, Pose>;
  /** Keyframe animations (from 26.1 on), by name: `bat.bat_flying`. */
  clips: Record<string, Clip>;
  /**
   * What worn things look like, by equipment asset: `diamond`, `elytra`, `saddle`, `red_carpet`, … Before 26.x the
   * same names, but the turtle helmet is `turtle` there and `turtle_scute` in 26.x.
   */
  equipment: Record<string, Equipment>;
  /** Armour trims (from 26.1 on). */
  trims?: Trims;
  /** By name: `kebab`. */
  paintings: Record<string, Painting>;
  /** The back and the edges of paintings. */
  paintingBack: TexturePart;
}

// ---- textures ----------------------------------------------------------------------------------------

/**
 * The packs, in the order {@link EntityTexture.pack} counts; keys of the manifest's `files`. Each is a run of PNG
 * files. Load one when the first texture of it is needed: 26.x has 0.3 MB in the first and 0.1 MB in each other.
 */
export const ENTITY_PACKS = ['entityPack', 'equipmentPack', 'blockEntityPack', 'paintingPack'] as const;
export type EntityPack = (typeof ENTITY_PACKS)[number];

export interface EntityTexture {
  /** Path below `textures/`, without `.png`: `entity/cow/cow_temperate`, `misc/shadow`. */
  name: string;
  /** Pixels of one frame. A model's `size` may be another one: its uv are fractions of that. */
  w: number;
  h: number;
  /** Index into {@link ENTITY_PACKS}, and the PNG's bytes there. */
  pack: number;
  at: number;
  len: number;
  /** Of the whole texture (default 0). How it is drawn says {@link ModelUse.draw}. */
  alpha?: AlphaClass;
  /** Animated (frames below each other in the PNG): as {@link BlockTexture.frames} (data.ts). */
  frames?: Array<[frame: number, ticks: number]>;
  interpolate?: true;
  /** Villager clothes: how much of the head they cover (default none), see the extra `profession`. */
  hat?: 'partial' | 'full';
}

/** A rectangle of a texture, pixels. */
export interface TexturePart { tex: number; x: number; y: number; w: number; h: number }

// ---- geometry ----------------------------------------------------------------------------------------

export interface PartTree {
  /** The texture size its uv count in. */
  size: [w: number, h: number];
  /** Parents before their children; the first one is the root, named ''. */
  parts: Part[];
}

/**
 * A part of a model. Its matrix is the parent's · translate(`at`) · rotateZ(rot[2]) · rotateY(rot[1]) ·
 * rotateX(rot[0]) · scale(`scale`). These are the values at rest; animations start from them. Up to 1.16.5 that is
 * how the entity stands still: what the client adds a swing to, and the places at age 0 of what never rests (the
 * rods of a blaze).
 *
 * Names are mostly unique in a tree. Where not, a name means the first one, nearest to the root. Older versions
 * scale and shift some models while drawing: there the parts hang on an extra part that does it (`baby_head` and
 * `baby_body` for babies, whose hat goes with the body, and `whole`).
 */
export interface Part {
  name: string;
  /** Index of the parent; the root has none. */
  parent?: number;
  at?: Vec3;
  rot?: Vec3;
  scale?: Vec3;
  cubes?: Cube[];
  /**
   * Not drawn (with its children) until the entity's state shows it. Only 1.8.9 to 1.16.5 say so: chests of donkeys
   * and llamas, the crossed `arms` of illagers, the arms of an armour stand, bridle and saddle of horses and the ears
   * of mules (parts of the one body there, later the extra `equipment` and models of their own). In 26.x the pose of
   * a model decides alone.
   */
  hidden?: true;
}

/**
 * A box from `from` to `from + size`, made larger by `grow` at both ends of each axis. Its sides lie in the texture
 * from `uv` = (u, v) on, with (w, h, d) = `size` (without `grow`):
 *
 * | side | texture u | runs along | texture v | runs along |
 * |---|---|---|---|---|
 * | top, -y | u+d … u+d+w | +x | v … v+d | -z |
 * | bottom, +y | u+d+w … u+d+2w | +x | v … v+d | -z |
 * | west, -x | u … u+d | -z | v+d … v+d+h | +y |
 * | north, -z | u+d … u+d+w | +x | v+d … v+d+h | +y |
 * | east, +x | u+d+w … u+2d+w | +z | v+d … v+d+h | +y |
 * | south, +z | u+2d+w … u+2d+2w | -x | v+d … v+d+h | +y |
 *
 * With `mirror` the finished box is turned round in x: what is said of -x holds for +x.
 */
export interface Cube {
  uv: [u: number, v: number];
  from: Vec3;
  size: Vec3;
  grow?: Vec3;
  mirror?: true;
  /** The texture is this many times as large as the tree says (default 1, 1). */
  uvScale?: [number, number];
  /** Only these sides, as bits: 1 top, 2 bottom, 4 north, 8 south, 16 west, 32 east (default all). */
  sides?: number;
}

// ---- what is drawn -----------------------------------------------------------------------------------

/**
 * How a texture gets on the screen; 26.x names these render types.
 *
 * | | alpha | back sides | light |
 * |---|---|---|---|
 * | `solid` | ignored | hidden | yes |
 * | `cutout` | below 0.1 not drawn | drawn | yes |
 * | `cutout_cull` | the same | hidden | yes |
 * | `translucent` | blended | drawn | yes |
 * | `translucent_cull` | blended | hidden | yes |
 * | `emissive` | blended | drawn | full |
 * | `eyes` | blended (before 26.x: added) | hidden | full, no shading |
 * | `swirl` | added, the texture moves | drawn | full, no shading |
 */
export type Draw = 'solid' | 'cutout' | 'cutout_cull' | 'translucent' | 'translucent_cull' | 'emissive' | 'eyes' | 'swirl';

/** A part tree with what moves it. */
export interface ModelUse {
  /** Index into `trees`. */
  tree: number;
  /** Key of `poses`. */
  pose: string;
  /** Default `cutout`. */
  draw?: Draw;
}

/**
 * A model's class: 26.x's name in snake case without `Model`, `adult_axolotl`. What it does to the parts
 * (setupAnim) is written by hand in render/entity/poses.
 */
export interface Pose {
  /** The class it extends: what does not know `cow` can try `quadruped`. */
  base?: string;
  /** The clips it plays, by the name of the field that holds them: `walk_animation` → `frog.frog_walk`. */
  clips?: Record<string, string>;
}

/**
 * Conditions, all of which must hold. The keys used:
 * - true or absent: `baby`, `angry`, `tame`, `nectar`, `sleeping`, `cold` (a shivering strider), `charging` (a
 *   shooting ghast, a vex), `invulnerable` (wither), `dangerous` (the blue wither skull), `tipped` (arrow), `toast`
 *   (a rabbit of that name), `small` (armour stand); of a conduit `hunting` and `vertical`;
 * - `variant`: the name in the registry or the client's enum: `temperate`, `white_splotched`, `red_blue`; before 1.14
 *   the profession of villagers and zombie villagers (`farmer`, `librarian`, `priest`, `smith`, `butcher`), in 1.8.9
 *   also `elder` (Guardian), `wither` (Skeleton), `villager` (Zombie);
 * - `type`: the biome of a villager's clothes (`plains`); in 1.8.9 which horse (`donkey`, `mule`, `zombie`, `skeleton`);
 * - `size` of a pufferfish (`big`, `medium`), `pattern` of a tropical fish (`kob`), `profession` and `level` (`1` to
 *   `5`) of a villager, `crackiness` (`low`, `medium`, `high`), `markings`, `color`, `weathering`.
 */
export type When = Record<string, string | true>;

/** The first rule whose conditions hold is used; the last one usually has none. A field left out: as without rules. */
export interface Rule {
  when?: When;
  /** Index into `textures`. */
  tex?: number;
  /** Key of the `models` beside the rules (default: `baby` for a baby where there is one, else `adult`). */
  model?: string;
}

export interface EntityLook {
  /** The renderer's class in snake case: `cow`, `thrown_item`, `noop` (draws nothing), … */
  renderer: string;
  /** Shadow on the ground: radius in blocks (default none; it shrinks with a baby), strength (default 1). */
  shadow?: [radius: number, strength?: number];
  /**
   * Of the whole model (default 1). What changes with the entity goes on top of it: the size of slimes, magma and
   * sulfur cubes (this is for size 1; a baby sulfur cube is twice this, and both kinds are moved, see its renderer),
   * phantoms (1 + 0.15 size), swelling creepers, a wither that has just been made.
   */
  scale?: number;
  /** How far a dead one falls over, degrees (default 90). */
  flip?: number;
  /** Block light it has at least (blazes: 15). */
  glow?: number;
  /** Drawn as its item, turned to the camera. */
  sprite?: { scale: number; bright?: true };
  /**
   * The bodies: `adult`, `baby`, and the ones only a rule names (fish of several sizes have no other). Empty when it
   * is not made of boxes (items, falling blocks, paintings, displays, …) or its boxes are not in a model: arrows
   * before 26.1, whose picture the page puts on a cross and a square itself.
   */
  models: Record<string, ModelUse>;
  /** Which texture and body. Empty when only the page can know (a player's own skin, a thrown item). */
  rules: Rule[];
  /** Drawn over the body, in this order. */
  extras?: Extra[];
}

/**
 * Drawn over the body. When and in which colour is up to the page, by `kind`:
 *
 * `armor` (models `helmet`, `chestplate`, `leggings`, `boots`, and `baby_…`), `wings`, `cape`, `ears`, `held_item`,
 * `head_item`, `carried_block`, `equipment` (saddles, horse armour, carpets, harnesses: `slot`), `wool`,
 * `wool_undercoat`, `collar`, `wolf_armor`, `markings`, `eyes` (always there, lit), `emissive`, `outer` (a second
 * skin: drowned, stray, bogged, …), `slime_outer`, `inner`, `pattern` (tropical fish), `swirl` (charged creeper,
 * wither), `profession` (villager clothes), `cracks`, `flower`, `mushrooms`, `pumpkin`, `wind`, `ropes`,
 * `spin_attack`, `arrows`, `stingers`, `parrots`, `death_rays`, `decoration` (a block on the model), `overlay` (a
 * trident's glint, the glow round a shulker bullet), `water_mask` (a boat: draws depth only, no water inside),
 * `shulker_head` (the body's hidden `head` with the body's texture, before 26.1).
 * Any other name is a class of a version newer than this list.
 */
export interface Extra {
  kind: string;
  /** Its own models; none: the body's one again. */
  models?: Record<string, ModelUse>;
  /** Its textures; none: an item's, a block's or by `slot`. */
  rules?: Rule[];
  /** The body's model again, but drawn like this. */
  draw?: Draw;
  /** Which part of an {@link Equipment} it shows: `horse_body`, `pig_saddle`, … */
  slot?: string;
}

/** A block the entity renderer draws. Where the block stands, and how it is turned, is up to the page. */
export interface BlockLook {
  /**
   * chest: `single`, `left`, `right`, before 1.13 `double` in the place of the two; banner: `standing`, `wall`,
   * `standing_flag`, `wall_flag`; bed: `head`, `foot`; sign: `standing`, `wall`; hanging_sign: `ceiling`,
   * `ceiling_middle`, `wall`; head: by type (`skeleton`, …); conduit: `shell`, `cage`, `eye`, `wind`;
   * decorated_pot: `base`, `sides`; copper_golem_statue: by pose (`standing`, `sitting`, `running`, `star`);
   * others: `main`.
   */
  models: Record<string, ModelUse>;
  /**
   * Conditions beside those of {@link When}: `material` (chest: `normal`, `trapped`, `ender`, `christmas`, `copper`,
   * …; signs: the wood), `color`, `pattern` (banner, pot: a pattern's asset name), `type` (chest: the model's name).
   * A rule's `model` tells whose texture it is where the models have several.
   */
  rules: Rule[];
}

// ---- keyframes ---------------------------------------------------------------------------------------

/**
 * Adds to the parts' values at rest. At time t each channel goes from the last keyframe before t to the next
 * one, by the next one's way: straight from `v` to that one's `pre`, or with `smooth` on the Catmull-Rom curve
 * through the `v` of the four around. Before the first and after the last one it stays.
 */
export interface Clip {
  /** Seconds. */
  length: number;
  loop?: true;
  /** By the part's name. */
  parts: Record<string, Channel[]>;
}

export interface Channel {
  /** `at` in pixels (y down), `rot` in radians, `scale` as what is added to the part's scale. */
  of: 'at' | 'rot' | 'scale';
  frames: Keyframe[];
}

export interface Keyframe {
  /** Seconds from the start. */
  t: number;
  v: Vec3;
  /** The value it is reached with, when that is not `v`. */
  pre?: Vec3;
  smooth?: true;
}

// ---- worn things -------------------------------------------------------------------------------------

/**
 * By where it is worn: `humanoid` (helmet, chestplate, boots), `humanoid_leggings`, `humanoid_baby`, `wings`,
 * `horse_body`, `wolf_body`, `llama_body`, `happy_ghast_body`, `nautilus_body`, `horse_saddle`, `pig_saddle`, …
 * Several layers are drawn over each other.
 */
export type Equipment = Record<string, EquipmentLayer[]>;

export interface EquipmentLayer {
  tex: number;
  /** Has the item's dye colour; the number is the colour without one, null: then it is not drawn. */
  dye?: number | null;
  /** A player's own elytra or cape texture goes before `tex`. */
  player?: true;
}

export interface Trims {
  /**
   * Grey pictures whose colours are swapped: the colour `key[i]` becomes the `i`th one of the material's palette.
   * By pattern (`coast`) and place (`humanoid`, `humanoid_leggings`).
   */
  patterns: Record<string, { tex: Record<string, number>; decal?: true }>;
  key: number[];
  /** By material: `gold`; `gold_darker` on golden armour, see `darker`. */
  palettes: Record<string, number[]>;
  /** Equipment asset → material → palette used instead, `iron` → `iron` → `iron_darker`. */
  darker: Record<string, Record<string, string>>;
}

/** Its size in blocks, and its picture. */
export interface Painting extends TexturePart { size: [w: number, h: number] }
