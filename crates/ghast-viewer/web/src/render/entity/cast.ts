/// <reference lib="dom" />
/**
 * What one version's entities, items and block models are drawn with, put together from its data set. Entities can be
 * drawn as soon as their file is there; items come a moment later, and until then hands are empty.
 */
import type { EntitiesFile, EntityPack } from '../../shared/entity-data.js';
import type { ItemsFile } from '../../shared/item-data.js';
import type { Fonts } from '../../ui/text.js';
import type { DataSet } from '../../world/dataset.js';
import { BlockTextures } from '../blocktextures.js';
import type { Device } from '../device.js';
import { Batch } from './batch.js';
import { Bearing } from './bearing.js';
import type { Being } from './being.js';
import { BlockFacts } from './blockfacts.js';
import { Bodies } from './bodies.js';
import { Cloths } from './cloths.js';
import { Fixtures, type Site } from './fixtures.js';
import { Handmade } from './handmade.js';
import { Labels } from './labels.js';
import { Library } from './library.js';
import { Shapes } from './shapes.js';
import { Sheets } from './sheets.js';
import { Skins } from './skinsheet.js';
import { Specials } from './specials.js';
import { Stacks } from './stacks.js';
import { Things } from './things.js';
import { Trimmings } from './trimmings.js';
import { Voids } from './voids.js';

/** Nothing: for a jar whose entities could not be read. */
export const NO_ENTITIES: EntitiesFile = { textures: [], trees: [], layers: {}, entities: {}, blocks: {}, poses: {}, clips: {}, equipment: {}, paintings: {}, paintingBack: { tex: 0, x: 0, y: 0, w: 0, h: 0 } };

export interface Parts {
  device: Device; set: DataSet; blocks: BlockTextures | null; entities: EntitiesFile; era: number;
  load(pack: EntityPack): Promise<ArrayBuffer>;
  fonts(): Fonts | null; site: Site; spawn(type: string): Being; players(): Iterable<Being>;
}

export class Cast {
  readonly batch: Batch; readonly sheets: Sheets; readonly library: Library; readonly bodies: Bodies; readonly things: Things; readonly labels: Labels; readonly fixtures: Fixtures;
  readonly specials: Specials; readonly skins: Skins; readonly hand: Handmade; readonly voids: Voids; readonly facts: BlockFacts;
  stacks: Stacks | null = null;
  /** The numbers of the two pictures of fire. */
  readonly fire: readonly number[];
  private readonly shapes: Shapes;
  private itemTextures: BlockTextures | null = null;

  constructor(private readonly p: Parts) {
    const { device, set, blocks, entities, era } = p, { gl } = device;
    this.sheets = new Sheets(gl, device.maxLayers);
    this.batch = new Batch(gl, this.sheets, blocks);
    this.batch.era = era;
    this.library = new Library(entities, this.batch, this.sheets, p.load);
    this.skins = new Skins(this.library, this.sheets);
    this.specials = new Specials(this.library, this.skins, new Cloths(this.library, this.sheets, era));
    this.facts = new BlockFacts(set);
    const numbers = blocks?.layers ?? new Uint16Array(set.blocks.textures.length);
    this.shapes = new Shapes(this.batch, this.facts, numbers);
    this.shapes.blockPack = new Uint8Array(set.pack);
    this.hand = new Handmade(this.batch);
    this.labels = new Labels(() => p.fonts(), this.sheets, this.hand);
    this.bodies = new Bodies(this.library, this.batch, this.skins, new Trimmings(this.library, this.sheets));
    this.things = new Things(this.batch, this.library, () => this.stacks, this.hand, this.labels);
    this.fixtures = new Fixtures(this.batch, this.facts, this.specials, () => this.stacks, this.labels, this.hand, this.bodies, p.site, era, (type) => p.spawn(type), () => p.players());
    this.fire = ['0', '1'].map((n) => numbers[Math.max(0, set.blocks.textures.findIndex((t) => t.name === `block/fire_${n}` || t.name === `blocks/fire_layer_${n}`))]);
    this.voids = new Voids(gl);
    void this.pictures();
  }

  /** The glint, and the stars in the end's portals. */
  private async pictures(): Promise<void> {
    const { library: l } = this, get = async (...names: string[]): Promise<ImageBitmap | null> => { const i = names.map((n) => l.indexOf(n)).find((x) => x !== undefined); return i === undefined ? null : l.picture(i); };
    try {
      const [item, armour, stars] = await Promise.all([get('misc/enchanted_glint_item', 'misc/enchanted_item_glint'), get('misc/enchanted_glint_armor', 'misc/enchanted_item_glint'), get('entity/end_portal/end_portal', 'entity/end_portal')]);
      if (item && armour) this.batch.setGlint(item, armour);
      if (stars) this.voids.picture(1, stars);
    } catch (e) { console.warn('entity pictures:', e); }
  }

  /** The items of the version and their pixels. */
  addItems(file: ItemsFile, pack: ArrayBuffer): void {
    const textures = this.itemTextures = new BlockTextures(this.p.device, file.textures, pack);
    this.batch.items = textures;
    this.shapes.items = { file, pack: new Uint8Array(pack), numbers: textures.layers };
    const stacks = this.stacks = new Stacks(this.shapes, this.specials, file);
    this.bodies.wardrobe.wear = file.wear;
    this.bodies.hands = new Bearing(stacks, this.specials, this.library, this.hand);
    // (chests on carts and in displays are models, not meshes)
    stacks.fixed = (c, state, m) => this.fixtures.alone(c, state, m);
  }

  /** Once per picture of the screen. */
  tick(tick: number): void {
    this.sheets.tick();
    this.labels.tick();
    this.itemTextures?.tick(tick);
  }

  get bytes(): number { return this.sheets.bytes + (this.itemTextures?.bytes ?? 0); }

  dispose(): void { this.batch.dispose(); this.sheets.dispose(); this.itemTextures?.dispose(); this.voids.dispose(); }
}
