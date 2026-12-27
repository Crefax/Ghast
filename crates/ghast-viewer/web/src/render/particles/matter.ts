/**
 * What pieces of blocks and items look like in the session's version: the texture they are cut from, and the colour the
 * block has where it stands. The states are the server's own.
 */
import type { Biome } from '../../shared/data.js';
import type { Item, WorldInfo } from '../../shared/protocol2.js';
import type { ItemSource } from '../../ui/icons.js';
import { itemEntry, resolveItem } from '../../ui/itemmodel.js';
import type { DataSet } from '../../world/dataset.js';
import { BiomeColors, biomesById } from '../../world/tint.js';
import type { BlockFacts } from '../entity/blockfacts.js';
import type { Cloth, Looks } from './system.js';
import type { Sprites } from './sprites.js';

/** The number of the biome at a block column; -1: not known. */
export type BiomeAt = (x: number, z: number) => number;
/** Where an item's data comes from (ui/assets.ts). */
export type Pantry = Pick<ItemSource, 'items' | 'itemTexture'>;

/** Dust of the blocks that fall by themselves; others have the colour they have from afar. */
const DUST: Record<string, number> = { sand: 0xdbd3a0, red_sand: 0xa95821, gravel: 0x807c7b, suspicious_sand: 0xdbd3a0, suspicious_gravel: 0x807c7b };
/** Tint rules that go by the biome, in the order of {@link BiomeColors.at}. */
const KINDS: Record<string, number> = { grass: 0, double_plant: 0, foliage: 1, dry_foliage: 2, water: 3 };

export class Matter implements Looks {
  private readonly cloths = new Map<number, { cloth: Cloth; kind: number } | null>();
  private readonly crumbs = new Map<string, Cloth>();
  private colors: BiomeColors | null = null;
  private info: WorldInfo | null = null;

  /** `numbers`: of the block textures on the GPU (blocktextures.ts). */
  constructor(private readonly set: DataSet, readonly facts: BlockFacts, private readonly numbers: ArrayLike<number>, private readonly sprites: Sprites, private readonly pantry: Pantry, private readonly biomeAt: BiomeAt) {}

  /** The world the bot is in, whose biomes have the colours. */
  world(info: WorldInfo | null): void {
    if (info === this.info && this.colors) return;
    this.info = info;
    const own: readonly Biome[] = this.set.biomes;
    this.colors = new BiomeColors(biomesById(own, info?.biomes.length ? info.biomes : undefined), new Uint8Array(this.set.colormaps), this.set.family === 'legacy');
  }

  pictures(name: string): readonly number[] | undefined { return this.sprites.of(name); }
  get rects(): Float32Array { return this.sprites.rects; }

  // ---- blocks

  /** The texture a block's pieces are cut from, an index into `BlocksFile.textures`. */
  private texture(state: number): number | undefined {
    const { blocks, table } = this.facts, info = this.facts.info(state);
    if (!info) return undefined;
    if (info.fluid) return blocks.fluids[info.fluid].still;
    const part = blocks.visuals[table.visual[state]]?.[0], ref = Array.isArray(part) ? part[0]?.[0] : part;
    if (ref === undefined) return undefined;
    const model = blocks.models[blocks.refs[ref].model];
    return model?.particle ?? Object.values(model?.elements[0]?.faces ?? {})[0]?.tex;
  }

  block(state: number, x: number, _y: number, z: number): Cloth | null {
    let c = this.cloths.get(state);
    if (c === undefined) {
      const texture = this.texture(state), rule = this.facts.info(state)?.tint?.[0];
      // (grass is thrown up as earth)
      const plain = rule === undefined || rule === null || rule === 'grass_block', kind = typeof rule === 'string' ? KINDS[rule] ?? -1 : -1;
      c = !texture ? null : { cloth: { sheet: this.numbers[texture], sprite: 0, blend: this.set.blocks.textures[texture].alpha === 2, tint: plain ? 0xffffff : this.facts.tint(state, 0) }, kind };
      this.cloths.set(state, c);
    }
    if (c && c.kind >= 0) c.cloth.tint = this.tint(c.kind, x, z) ?? c.cloth.tint;
    return c && c.cloth;
  }

  private tint(kind: number, x: number, z: number): number | undefined {
    const biome = this.biomeAt(x, z);
    return biome < 0 || !this.colors ? undefined : this.colors.at(kind, biome, x, z);
  }

  /** The colour of falling leaves. */
  leaf(state: number, x: number, z: number): number {
    const rule = this.facts.info(state)?.tint?.[0];
    return typeof rule === 'number' ? rule : (typeof rule === 'string' ? this.tint(KINDS[rule], x, z) : undefined) ?? this.facts.tint(state, 0);
  }

  dust(state: number, x: number, _y: number, z: number): number {
    const { facts, set } = this, name = facts.name(state), known = facts.legacy && name === 'sand' && (state & 15) === 1 ? DUST.red_sand : DUST[name];
    if (known !== undefined) return known;
    const cloth = this.block(state, x, 0, z), texture = this.texture(state);
    if (!cloth || !texture) return 0xffffff;
    // the last pixel of the mipmaps is the mean of the texture
    const t = set.blocks.textures[texture];
    let at = t.at;
    for (let s = t.size; s > 1; s >>= 1) at += s * s * 4;
    const px = new Uint8Array(set.pack, at, 4), part = (i: number): number => Math.round(px[i] * (cloth.tint >> 16 - 8 * i & 255) / 255);
    return part(0) << 16 | part(1) << 8 | part(2);
  }

  // ---- items

  /** The colour of what is in a splash potion of 1.8.9, by its metadata. */
  potion(data: number): number { return this.pantry.items()?.potions[data & 15] ?? 0x385dc6; }

  item(it: Item): Cloth | null {
    const items = this.pantry.items();
    if (!items) return null;
    const key = `${itemEntry(items, it)} ${it.damage ?? 0} ${it.brew ?? ''}`, known = this.crumbs.get(key);
    if (known) return known;
    const { blocks } = this.set;
    for (const { model } of resolveItem(items, it, { context: 'ground' })) {
      const index = model.particle ?? model.flat?.[0] ?? (model.block === undefined ? model.boxes && Object.values(model.boxes[0]?.faces ?? {})[0]?.tex : blocks.models[model.block]?.particle);
      if (index === undefined) continue;
      if (model.block !== undefined || model.blockTextures) return this.keep(key, { sheet: this.numbers[index], sprite: 0, blend: blocks.textures[index]?.alpha === 2, tint: 0xffffff });
      const texture = items.textures[index], sprite = texture && this.sprites.cell(texture.name, () => this.pantry.itemTexture(texture, texture.frames?.[0][0] ?? 0));
      // (its picture may be on its way: it is not kept then)
      return typeof sprite === 'number' ? this.keep(key, { sheet: -1, sprite, blend: texture.alpha === 2, tint: 0xffffff }) : null;
    }
    return null;
  }
  private keep(key: string, c: Cloth): Cloth {
    // (a cell may have been given to another item since: all is asked again now and then)
    if (this.crumbs.size >= 32) this.crumbs.clear();
    this.crumbs.set(key, c);
    return c;
  }
}
