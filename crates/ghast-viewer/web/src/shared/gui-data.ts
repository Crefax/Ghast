/**
 * What the screen around the world is made of: the files `gui`, `font`, `lang` and `particles` of the manifest
 * (data.ts) and the pictures that belong to them. `src/assets/gui` and its neighbours in Rust make them from the
 * client jar, `src/assets/gui/data.rs` holds the same types. Types only, no code.
 *
 * All versions have one set of names, those of 26.x (`textures/gui/sprites`): the sheets of the older ones
 * (`icons.png`, `widgets.png`, the containers') are cut up. A name a version has no picture for is missing.
 *
 * Conventions as in data.ts: names without `minecraft:`, colours 0xRRGGBB, a field with its default value is
 * left out. Sizes are GUI pixels.
 */

import type { AlphaClass } from './data.js';

export interface GuiFile {
  /** By {@link GUI_ATLASES}: the size of each picture. */
  atlases: Array<[w: number, h: number]>;
  /**
   * By name:
   * - `hud/…`: `hud/hotbar`, `hud/hotbar_selection`, `hud/heart/poisoned_half`, `hud/food_full`, `hud/air`,
   *   `hud/crosshair`, `hud/experience_bar_progress`, `hud/jump_bar_background`, `hud/locator_bar_dot/bowtie`, …
   * - `boss_bar/pink_progress`, `boss_bar/notched_6_background`, …; 1.8.9 has one bar, called `pink` here;
   * - `icon/ping_5` … `icon/ping_1`, `icon/ping_unknown`;
   * - `mob_effect/speed`: the icons of effects;
   * - `container/…`: what lies on a container's background (`container/furnace/lit_progress`,
   *   `container/slot/helmet`), and the backgrounds: `container/generic_54`, cut to what is drawn, from its corner;
   * - `tooltip/background`, `tooltip/frame` (26.x; before, a tooltip is made of gradients);
   * - `toast/advancement`, …;
   * - `map/background`, `map/decorations/player`, …
   */
  sprites: Record<string, GuiSprite>;
  /** Pictures that are repeated, stretched over the screen or hung in the sky: textures of their own. */
  images: Partial<Record<GuiImageName, GuiImage>>;
  /**
   * The stars, the same in all versions, from a java.util.Random made from `seed`. `count` times: x, y, z =
   * nextFloat() * 2 - 1 each, s = `size` + nextFloat() * `spread`; one with x² + y² + z² >= 1 or <= 0.01 is
   * dropped at once, else a = nextDouble() * 2π and the star is a square of half the side s, turned by a, in the
   * direction x, y, z at `distance` blocks.
   */
  stars: { seed: number; count: number; size: number; spread: number; distance: number };
  /**
   * The points on the locator bar (26.x), by the style in the waypoint's icon (`default`, `bowtie`): names of `sprites`
   * by distance d. Below `near` the first, from `far` on the last; between, of three the middle one, else number
   * 1 + floor((d - near) / (far - near) * (count - 2)). White, to be multiplied with the waypoint's colour.
   */
  waypoints?: Record<string, { near: number; far: number; sprites: string[] }>;
}

/**
 * The pictures with the sprites, PNG; keys of the manifest's `files`. The first one is needed at once, load the
 * others with the first sprite that is drawn of them.
 */
export const GUI_ATLASES = ['guiHud', 'guiContainer', 'guiMap'] as const;

export interface GuiSprite {
  /** Index into {@link GUI_ATLASES} (default 0). */
  atlas?: number;
  /** The rectangle in it: of the first frame, when there are several. */
  x: number;
  y: number;
  w: number;
  h: number;
  /**
   * Drawn in another size than `size`, the borders stay as they are: left, top, right, bottom. The rest is
   * repeated, starting at the left and top border, or stretched with `stretch`.
   */
  nine?: { border: [number, number, number, number]; size: [w: number, h: number]; stretch?: true };
  /** Repeated instead of stretched, in pieces of this size. */
  tile?: [w: number, h: number];
  /** Animated: the frames lie below each other; as {@link BlockTexture.frames} (data.ts). */
  frames?: Array<[frame: number, ticks: number]>;
  interpolate?: true;
}

/**
 * - `sun`; `moon`: 4 × 2 pictures, the phases 0 (full) to 7 row by row, in all versions;
 * - `end_flash` (26.x), `end_sky` (repeated 16 times over each side of the box), `clouds` (one texel is 12 × 12
 *   blocks), `rain`, `snow`, `forcefield` (the world border);
 * - `shadow`: under entities (also in the entity pack);
 * - `glint_item`, `glint_armor`: before 26.x the same picture;
 * - `underwater`, `powder_snow`, `nausea`, `pumpkin`, `vignette`, `spyglass`: over the whole screen.
 */
export type GuiImageName =
  | 'sun' | 'moon' | 'end_flash' | 'end_sky' | 'clouds' | 'rain' | 'snow' | 'forcefield' | 'shadow'
  | 'glint_item' | 'glint_armor'
  | 'underwater' | 'powder_snow' | 'nausea' | 'pumpkin' | 'vignette' | 'spyglass';

/**
 * The packs with the images: PNG files back to back. The first has what every session needs soon (the sky), the
 * second the rest.
 */
export const IMAGE_PACKS = ['skyPack', 'screenPack'] as const;

export interface GuiImage {
  w: number;
  h: number;
  /** Index into {@link IMAGE_PACKS} (default 0), and the PNG's bytes there. */
  pack?: number;
  at: number;
  len: number;
  alpha?: AlphaClass;
  /** Filtered (default: nearest texel). */
  blur?: true;
  /** Not repeated (default: repeated). */
  clamp?: true;
}

// ---- font --------------------------------------------------------------------------------------------

/** `font`; its picture is the PNG `fontImage`: white glyphs, to be multiplied with the text's colour. */
export interface FontFile {
  /** Size of `fontImage`. */
  w: number;
  h: number;
  /**
   * `default`, `alt` (the enchanting table's letters), `illageralt` (26.x) and `uniform`. A component's `font`
   * names one; one that is not here is `default`.
   */
  fonts: Record<string, Font>;
  /** Before 26.x: the fallback of all fonts for the characters they do not have. */
  unicode?: UnicodePages;
}

/**
 * Look a character (a code point) up in `spaces`, then in the `sets` in order; then in {@link UnicodePages}.
 * What is nowhere has to come from a font of the browser: from 26.x on the jar has only the pictures here
 * (Latin, Greek, Cyrillic, symbols), the client loads the rest (GNU Unifont) from elsewhere. Draw such a glyph
 * 8 pixels high with the baseline of the others.
 *
 * A line is 9 pixels high, its baseline 7 below the top.
 */
export interface Font {
  /** Characters without a picture: the width in pixels. */
  spaces: Record<string, number>;
  sets: GlyphSet[];
}

/**
 * Glyphs in a grid of equal cells in `fontImage`: character i of `chars` is in column i % `columns` of row
 * floor(i / `columns`), at x + column * w, y + row * h.
 *
 * It is drawn `height` pixels high and w * height / h wide, its top `7 - ascent` below the top of the line. Then
 * the pen moves on by `advance[i]`: the last column with anything in it, scaled and rounded, + 1 (computed here as
 * the client does). Bold: drawn again 1 pixel further right, and 1 more to move on. The shadow is 1 pixel to the
 * right and down, a quarter as bright. Italic: the top leans right by 1 - 0.25 · (its distance from the line's
 * top) pixels, the bottom likewise.
 */
export interface GlyphSet {
  x: number;
  y: number;
  /** Of a cell, texels. */
  w: number;
  h: number;
  columns: number;
  height: number;
  ascent: number;
  /** One code point per cell; U+0000 is an empty cell. */
  chars: string;
  /** By cell. */
  advance: number[];
}

/**
 * The glyphs of the whole basic plane, 256 to a page: a PNG of 16 × 16 cells of 16 × 16 texels, drawn at half the
 * size, its top on the line's top. Page p has the characters p * 256 …; one not in `pages` has none.
 *
 * `sizes[c]` = first column << 4 | last column of the character c, 0: it has no glyph. Only these n = last - first
 * + 1 columns are drawn, and the pen moves on by n / 2 + 1: in 1.16.5 rounded down, in the legacy family not
 * (only when it measures a text). Bold and shadow are half a pixel off instead of a whole one.
 */
export interface UnicodePages {
  /** Page → index into {@link UNICODE_PACKS} and the PNG's bytes there. */
  pages: Record<string, [pack: number, at: number, len: number]>;
  /** The 65536 bytes of `sizes`, in the pack `unicodeSizes`. */
  sizes: 'unicodeSizes';
}

/**
 * Keys of the manifest's `files`. Pages 00 to 33 (alphabets and symbols), 34 to 9f (Chinese characters), the rest
 * (Korean, …). Load one when a character of it turns up.
 */
export const UNICODE_PACKS = ['unicodePack', 'unicodeHanPack', 'unicodeRestPack'] as const;

// ---- language ----------------------------------------------------------------------------------------

/**
 * `lang`: the English texts by translation key; other languages are not in the jar. In a text `%s` stands for the
 * next argument, `%1$s` for the first one, `%%` for a percent sign (`%d` and `%.2f` of the older files are `%s` here).
 * A key that is not here: the component's `fallback`, else the key itself. Texts of the client's own menus
 * (options, key names, narrator, …) are left out.
 */
export type LangFile = Record<string, string>;

// ---- particles ---------------------------------------------------------------------------------------

/**
 * `particles`; the pictures are in the PNG `particleAtlas`. Names of particles and sprites are those of 1.16.5 and
 * later, also for the sheets of the older versions.
 */
export interface ParticlesFile {
  /** Size of `particleAtlas`. */
  w: number;
  h: number;
  /** `generic_0`, `flame`, `explosion_15`, …: rectangles in the atlas, there is a transparent texel between them. */
  sprites: Record<string, ParticleSprite>;
  /**
   * The sprites of a particle: `smoke` → `generic_7` … `generic_0`. A particle that ages goes through them in this
   * order, others take one by chance or the only one. Particles that show a block or an item, or nothing by
   * themselves (`explosion_emitter`), are not here or have an empty list.
   */
  particles: Record<string, string[]>;
  /** Legacy family: the name in `particles` by the particle's number on the wire. */
  ids?: string[];
}

export type ParticleSprite = [x: number, y: number, w: number, h: number, frames?: Array<[frame: number, ticks: number]>];
