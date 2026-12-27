/**
 * How items look: the files `items` and `itemPack` of the manifest (data.ts). `src/assets/items` in Rust makes
 * them from the client jar, `src/assets/items/data.rs` holds the same types. Types only, no code.
 *
 * Every version speaks 26.x here: the item trees of `items/*.json` with the model names replaced by numbers.
 * The overrides of 1.12.2 and 1.16.5, and what 1.8.9 has in code (bow, rod, compass, clock), are the same kind
 * of trees; the transforms of 1.8.9 are converted, so that one way of drawing fits all (see {@link ItemDisplay}).
 *
 * Conventions as in data.ts: names without `minecraft:`, colours 0xRRGGBB, model coordinates 0..16 per block, a
 * field with its default value is left out.
 */

import type { BlockElement, BlockTexture } from './data.js';

export interface ItemsFile {
  /**
   * The textures only items have; their pixels are in `itemPack`, laid out like the block pack (see
   * {@link BlockTexture}; most are 16 texels a side). Index 0 is the missing texture.
   */
  textures: BlockTexture[];
  /** Index 0 is the missing model. */
  models: ItemModel[];
  /** The distinct sets of transforms; index 0 is empty: no transform anywhere. */
  displays: ItemDisplay[];
  /**
   * What an item draws, by name: in 26.x the name in its `item_model` component (without one: the item's own),
   * in 1.16.5 the item's, in the legacy family what `ids` says. No entry: `models[0]`.
   */
  items: Record<string, ItemNode>;
  /**
   * Legacy family: the name in `items` by registry name and metadata (`dye:4`), or when there is none of that by the
   * registry name (`bow`: the metadata is wear, or says something else). Also by the item's number, for recordings of
   * revision 1: `351:4`, `261`.
   */
  ids?: Record<string, string>;
  /**
   * Legacy family: the English names by the same keys. (Later the language file has them as `item.minecraft.<name>`
   * or `block.minecraft.<name>`.) Potions and spawn eggs only say what they are, not of what.
   */
  names?: Record<string, string>;
  /**
   * 1 uncommon (yellow), 2 rare (aqua), 3 epic (light purple), the rest is common (white); by name, in the legacy
   * family by registry name (`golden_apple:1` before `golden_apple`). Only for stacks that come without a rarity (old
   * recordings). An enchanted item is rarer: in the legacy family one that is not listed here is rare, later common and
   * uncommon ones are rare and rare ones epic. (Not enchanted books: their enchantments are only stored.)
   */
  rarity: Record<string, 1 | 2 | 3>;
  /**
   * Items that glitter without an enchantment: names of `items`, in the legacy family also a key of `ids`
   * (`golden_apple:1`) where only that one does.
   */
  foil: string[];
  /** Before 26.x: potions with an effect glitter too (all that can be drunk or thrown, not the arrows). */
  potionFoil?: true;
  /** Items that can be worn or put on a mob: the place, and what it looks like there (`equipment` in entity-data.ts). */
  wear: Record<string, [slot: WearSlot, equipment: string]>;
  /** Items whose hand does not dip when they are changed for another one, or is slower (26.x: spears, 1.95). */
  swap?: Record<string, false | number>;
  /** Items that may be drawn larger than their slot (26.x). */
  oversized?: string[];
  /**
   * Colours of potions by name (`swiftness`; 1.8.9: by the low four bits of the metadata), for the tint `potion`.
   * Not in the list: no effects, the tint's default. A potion of its own effects has the mean of theirs, each
   * counted (amplifier + 1) times, of those that show particles.
   */
  potions: Record<string, number>;
  /** Colours of effects by name (`speed`), for potions of their own effects and the particles around a mob. */
  effects: Record<string, number>;
  /**
   * Before 26.x: the two colours of spawn eggs for the tint `spawn_egg`, by the name of the entity (as in SPAWN
   * without `minecraft:`; 1.8.9: also by the egg's metadata).
   */
  eggs?: Record<string, [base: number, spots: number]>;
}

export type WearSlot = 'head' | 'chest' | 'legs' | 'feet' | 'body' | 'saddle';

// ---- models ------------------------------------------------------------------------------------------

/**
 * A model: at most one of `block`, `flat` and `boxes`; with none of them it draws nothing (what the base of a
 * special model says is only `display`, `front` and `particle`).
 */
export interface ItemModel {
  /** The boxes and textures of `BlocksFile.models[block]`. */
  block?: number;
  /**
   * A flat item: its textures over each other, the lowest first; the n-th has the tint n. See {@link FLAT_ITEM}
   * for the shape.
   */
  flat?: number[];
  /** Boxes of its own. */
  boxes?: BlockElement[];
  /** The numbers in `flat` and `boxes` point into `BlocksFile.textures` instead of `ItemsFile.textures`. */
  blockTextures?: true;
  /** Index into `displays` (default 0). */
  display?: number;
  /**
   * In a slot the light comes from the front, as on flat things (default: from the side, as on blocks). A stack
   * takes the light of its first model.
   */
  front?: true;
  /**
   * Texture of the crumbs when it is eaten or breaks (of the list the model's other textures are in). Absent: the
   * first one of `flat`, or that of the block model.
   */
  particle?: number;
}

/**
 * How a flat item is made of a texture of w × h texels (all lengths in 0..16):
 *
 * - a face to the south over the whole square at z = `front` with the uv 0, 0, 16, 16, and one to the north at
 *   z = `back` with the uv 16, 0, 0, 16;
 * - for each texel that is not transparent (alpha > 0) and has a transparent neighbour, or the picture's edge, on
 *   one of its four sides: a face on that side from z 7.5 to 8.5 that shows this texel. Texels beside each other
 *   along the edge share a face. Those above and below look up and down; the ones of left edges look east and
 *   those of right edges west: inwards, a quirk of all versions. As back sides are not drawn, one sees the far
 *   edges from the side, through the near ones.
 *
 * An animated texture has the side faces of all its frames at once. Layer n of 26.x stands out by n * 0.001 to
 * all sides and has uv 0.01 of a texel smaller on the sides, so that nothing flickers.
 */
export const FLAT_ITEM = { back: 7.51, front: 8.49 } as const;

/**
 * Where a model goes, by the place it is seen in. No entry: as it is. The matrix of a model in a place is
 *
 * translate(t) · rotateX(rx) · rotateY(ry) · rotateZ(rz) · scale(s) · translate(-½, -½, -½) · `at`
 *
 * on a model that fills the block from 0 to 1, `at` being the one of its {@link ItemNode}. In a left hand (both
 * persons) t.x, ry and rz change their sign, whether the transform is the left one or, without that, the right one.
 *
 * What goes before it is that of the versions from 1.9 on, in 1.8.9 too:
 * - third person: the arm · rotateX(-90°) · rotateY(180°) · translate(±1/16, 1/8, -5/8), + for the right arm;
 * - first person: translate(±0.56, -0.52 - 0.6 · lowered, -0.72) and the swing;
 * - ground: translate(0, bob + h, 0) · rotateY(spin), h = 0.25 · s.y of this transform, in 26.x 1/16 - the lowest
 *   point of the model after its transform;
 * - fixed (item frame): scale(½);
 * - gui: translate(the slot's middle) · scale(16, -16, 16);
 * - head: translate(0, -¼, 0) · rotateY(180°) · scale(0.625, -0.625, -0.625) in the head's part.
 */
export interface ItemDisplay {
  thirdperson_righthand?: ItemTransform;
  thirdperson_lefthand?: ItemTransform;
  firstperson_righthand?: ItemTransform;
  firstperson_lefthand?: ItemTransform;
  head?: ItemTransform;
  gui?: ItemTransform;
  ground?: ItemTransform;
  fixed?: ItemTransform;
  /** On a shelf (26.x). */
  on_shelf?: ItemTransform;
}

export type ItemContext = keyof ItemDisplay;

/** Angles in degrees, translation in blocks. */
export type ItemTransform = [
  rx: number, ry: number, rz: number,
  tx: number, ty: number, tz: number,
  sx: number, sy: number, sz: number,
];

// ---- the trees ---------------------------------------------------------------------------------------

/**
 * What an item draws, depending on the stack, who holds it and where it is seen. A number alone is a model
 * without tints, the case of nine items out of ten.
 */
export type ItemNode =
  | number
  | ItemModelNode
  | ItemSpecialNode
  | ItemCompositeNode
  | ItemConditionNode
  | ItemSelectNode
  | ItemRangeNode
  /** The item the pointer is on in a bundle: that stack's own tree. */
  | { type: 'bundle/selected_item' }
  /** Nothing. */
  | { type: 'empty' };

/** Column-major 4 × 4 (the last row is 0, 0, 0, 1), blocks; the ones of the nodes above are multiplied in. */
export type ItemMatrix = number[];

export interface ItemModelNode {
  type: 'model';
  /** Index into `models`. */
  model: number;
  /** By {@link BlockFace.tint} of the faces, or by layer. */
  tints?: ItemTint[];
  at?: ItemMatrix;
}

/** Things the entity renderer has models for. */
export interface ItemSpecialNode {
  type: 'special';
  /** Index into `models`: the transforms, the light in a slot and the particle. */
  base: number;
  special: SpecialModel;
  /**
   * Puts the model tree (`PartTree` in entity-data.ts, in blocks: 1/16 of its numbers) into the block. Unlike
   * with entities nothing turns the tree upright before it: this matrix does.
   */
  at?: ItemMatrix;
}

/** All of them are drawn. */
export interface ItemCompositeNode { type: 'composite'; models: ItemNode[] }

/**
 * | property | true when |
 * |---|---|
 * | `using_item` | the holder uses this stack (draws the bow, blocks with the shield, eats, …) |
 * | `fishing_rod/cast` | a player holds the rod in the main hand, or in the other one and none in the main hand, and its float is out |
 * | `broken` | one use before the end: damage >= the maximum - 1 (elytra) |
 * | `damaged` | damage > 0 |
 * | `has_component` | the stack has `component` (26.x; `lodestone_tracker` in 1.16.5: the tag `LodestoneTracked`) |
 * | `bundle/has_selected_item` | something in the bundle is selected |
 * | `splash` | 1.8.9: the potion's metadata has the bit 0x4000 |
 *
 * Others (from data packs) are passed on with their arguments; one that is not known is false.
 */
export interface ItemConditionNode {
  type: 'condition';
  property: string;
  component?: string;
  on_true: ItemNode;
  on_false: ItemNode;
  [argument: string]: unknown;
}

/**
 * The first case that lists the property's value, else the fallback (without one the missing model).
 *
 * | property | value |
 * |---|---|
 * | `display_context` | the place: a key of {@link ItemDisplay}, or `none` |
 * | `charge_type` | what a crossbow is loaded with: `none`, `arrow`, `rocket` (any firework among it) |
 * | `trim_material` | the material of the armour trim: `gold` |
 * | `block_state` | the property `block_state_property` in the stack's component `block_state` |
 * | `local_time` | this computer's time in the form `pattern`: `MM-dd` |
 * | `context_dimension` | `overworld`, `the_nether`, `the_end` |
 * | `main_hand` | the holder's main hand: `left`, `right` |
 *
 * One that is not known has the fallback.
 */
export interface ItemSelectNode {
  type: 'select';
  property: string;
  block_state_property?: string;
  pattern?: string;
  cases: Array<{ when: string[]; model: ItemNode }>;
  fallback?: ItemNode;
  [argument: string]: unknown;
}

/**
 * The last entry whose threshold is at most the property's value times `scale` (default 1), else the fallback
 * (without one the missing model). The entries are in order.
 *
 * | property | value |
 * |---|---|
 * | `use_duration` | ticks the holder has been using this stack, or 0 (`remaining`: that are left) |
 * | `use_cycle` | ticks left modulo `period` while in use, or 0 |
 * | `crossbow/pull` | ticks in use / (25 - 5 · the level of quick charge), 0 when loaded |
 * | `compass` | the needle, 0..1: ½ + ¼ - yaw / 360° + atan2(dz, dx) / 2π to the `target`; see below |
 * | `time` | `source` `daytime`: the sun's angle / 360° (0 at noon); `random`: a new random number every tick |
 * | `damage`, `count` | of the maximum (`normalize` false: the number itself) |
 * | `cooldown` | what is left of it, 0..1 |
 * | `custom_model_data` | entry `index` of the numbers in the component, 0 without |
 *
 * `target`: `spawn`, `lodestone` (the one in the stack), `recovery` (where the player died last); with none, in
 * another dimension: a random direction. Needles follow late unless `wobble` is false: every game tick
 * speed = 0.8 · (speed + 0.1 · the shortest way to the value), 0.9 for `time`, and the needle moves by it. For the
 * player's own compass only the part with the yaw is late. One that is not known is 0.
 */
export interface ItemRangeNode {
  type: 'range_dispatch';
  property: string;
  scale?: number;
  target?: string;
  source?: string;
  period?: number;
  wobble?: false;
  entries: Array<{ threshold: number; model: ItemNode }>;
  fallback?: ItemNode;
  [argument: string]: unknown;
}

/**
 * The colour of the faces with this number: a constant, or
 * - `dye`: the stack's dye colour (leather, wolf armour);
 * - `potion`: the potion's colour: its own one, else `potions`, else the mean of its effects;
 * - `firework`: the mean of the star's colours, channel by channel, rounded down;
 * - `map_color`: the map's marker colour (up to 26.2);
 * - `team`: the colour of the holder's team;
 * - `spawn_egg`: `eggs` by the egg's entity, `index` 0 or 1;
 * - `custom_model_data`: colour `index` of the component.
 *
 * `default` where the stack has none.
 */
export type ItemTint = number | { type: string; default: number; index?: number };

/**
 * What the entity renderer draws, in the words of `EntitiesFile.blocks` (entity-data.ts), where the models and
 * textures are; `shield` and `trident` are the layers `shield#main` and `trident#main`.
 */
export type SpecialModel =
  /** `material`: `normal`, `trapped`, `ender`, `christmas`, `copper_exposed`, …; `type` `single` when absent. */
  | { kind: 'chest'; material: string; type?: string; openness?: number }
  /** Before 26.2, one half each. */
  | { kind: 'bed'; part: 'head' | 'foot'; color: string }
  /** Pole and cloth; the patterns are the stack's (legacy family: a `Base` there goes before `color`). */
  | { kind: 'banner'; color: string }
  /** Without patterns its texture is `entity/shield/shield_base_nopattern`, with them and the cloth `…/shield_base`. */
  | { kind: 'shield' }
  | { kind: 'trident' }
  | { kind: 'conduit' }
  /** The four sherds are the stack's. */
  | { kind: 'decorated_pot' }
  /** `type`: as the models of `head`; `player` has the skin in the stack. */
  | { kind: 'head'; type: string }
  /** Without a colour it is the plain purple one. */
  | { kind: 'shulker_box'; color?: string; openness?: number }
  /** `pose`: `standing`, `sitting`, `running`, `star`. */
  | { kind: 'copper_golem_statue'; pose: string; weathering?: string }
  /** Of a version newer than this list; `texture` and the like as in the file. */
  | { kind: string; [argument: string]: unknown };
