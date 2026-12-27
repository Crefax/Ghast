/** Items as they look in a slot: blocks as small models, flat pictures, chests and heads, and the glint of enchanted ones. */
import type { BlockTexture, BlocksFile } from '../shared/data.js';
import type { BlockLook, EntitiesFile, Rule } from '../shared/entity-data.js';
import type { ItemContext, ItemsFile, SpecialModel } from '../shared/item-data.js';
import type { Item } from '../shared/protocol2.js';
import { lay } from '../render/entity/cloths.js';
import { dyeRgb } from '../render/entity/facts.js';
import { bakeModel } from '../world/bake.js';
import { bare } from './components.js';
import { displayMatrix, hasBrew, itemEntry, resolveItem, type ItemPart, type ItemPlace } from './itemmodel.js';
import { bitmap, pixels, type Bitmap, type Painter } from './raster.js';
import { frameAt } from './gui.js';
import { titleCase } from './itemtext.js';
import { apply, product, render, scaled, slab, treeQuads, type Quad, type Texels } from './solid.js';

/** Where the icons' data comes from. Null everywhere: it is being loaded (asking loads it), `ItemIcons.arrived` says when it is there. */
export interface ItemSource {
  items(): ItemsFile | null;
  blocks(): BlocksFile | null;
  entities(): EntitiesFile | null;
  /** The largest picture of a texture, by its frame in the pack. */
  itemTexture(t: BlockTexture, frame: number): Texels | null;
  blockTexture(t: BlockTexture, frame: number): Texels | null;
  entityTexture(index: number): Texels | null;
  skin(path: string | undefined): Texels | null;
  glint(): Texels | null;
}

export interface Icons {
  /** Another number when data arrived: icons can look different now. */
  readonly version: number;
  /** The icon of a stack in the rectangle (GUI pixels). */
  draw(p: Painter, it: Item, x: number, y: number, w: number, h: number, tick: number): void;
  /** It looks different from tick to tick. */
  animated(it: Item): boolean;
  /** The name of an old version's item, where the language file cannot tell it. */
  name(it: Item): string | undefined;
  /** 0 common, 1 uncommon, 2 rare, 3 epic, as the item is without enchantments. */
  rarity(it: Item): number;
}

/** The sixteen dyes as banners and shields are coloured with them. */
const DYES: Record<string, number> = {
  white: 0xf9fffe, orange: 0xf9801d, magenta: 0xc74ebd, light_blue: 0x3ab3da, yellow: 0xfed83d, lime: 0x80c71f, pink: 0xf38baa, gray: 0x474f52,
  light_gray: 0x9d9d97, silver: 0x9d9d97, cyan: 0x169c9c, purple: 0x8932b8, blue: 0x3c44aa, brown: 0x835432, green: 0x5e7c16, red: 0xb02e26, black: 0x1d1d21,
};

/** Pictures kept. */
const KEPT = 512;

export class ItemIcons implements Icons {
  version = 0;
  private readonly icons = new Map<string, Bitmap | null>();
  /** Something was not there yet while an icon was made: it is not kept. */
  private waiting = false;

  /** `game`: the version (the minor of 1.x, else the major). */
  constructor(private readonly source: ItemSource, private readonly game: () => number, private readonly place: () => ItemPlace = () => ({ context: 'gui' })) {}

  /** Data arrived, or it is another version's: every icon is made again. */
  arrived(): void { this.icons.clear(); this.version++; }

  name(it: Item): string | undefined {
    const items = this.source.items();
    return items ? this.keyed(items.names, it) ?? (it.id.startsWith('#') ? titleCase(itemEntry(items, it)) : undefined) : undefined;
  }
  rarity(it: Item): number { return this.keyed(this.source.items()?.rarity, it) ?? 0; }

  /** An entry by registry name and metadata, else by the name (`#351`: by the number). */
  private keyed<T>(table: Record<string, T> | undefined, it: Item): T | undefined {
    const id = bare(it.id).replace(/^#/, '');
    for (const key of [`${id}:${it.damage ?? 0}`, id]) if (table && Object.hasOwn(table, key)) return table[key];
    return undefined;
  }

  /** Enchanted, or one of those that always look so. */
  glitters(it: Item): boolean {
    const items = this.source.items(), id = bare(it.id).replace(/^#/, '');
    if (it.glint !== undefined || !items) return !!it.glint;
    return items.foil.includes(itemEntry(items, it)) || items.foil.includes(`${id}:${it.damage ?? 0}`) || (!!items.potionFoil && hasBrew(items, it));
  }

  animated(it: Item): boolean { return (this.glitters(it) && !!this.source.glint()) || this.parts(it).some(p => this.textures(p).some(t => t?.frames)); }

  private parts(it: Item): ItemPart[] { const items = this.source.items(); return items ? resolveItem(items, it, this.place()) : []; }

  /** The textures of a part that is a flat picture or boxes. */
  private textures({ model }: ItemPart): Array<BlockTexture | undefined> {
    const items = this.source.items()!, blocks = this.source.blocks(), list = model.blockTextures ? blocks?.textures : items.textures;
    if (model.flat) return model.flat.map(n => list?.[n]);
    if (model.block !== undefined) return blocks ? used(blocks.models[model.block]?.elements ?? []).map(n => blocks.textures[n]) : [];
    return used(model.boxes ?? []).map(n => list?.[n]);
  }

  draw(p: Painter, it: Item, x: number, y: number, w: number, h: number, tick: number): void {
    const size = Math.max(1, Math.round(16 * p.scale)), icon = this.icon(it, size, tick);
    if (!icon) return;
    const glint = this.glitters(it) ? this.source.glint() : null;
    p.blit(glint ? shimmer(icon, glint, tick, this.game()) : icon, 0, 0, size, size, x, y, w, h);
  }

  /** Its picture, `size` pixels a side; null: its data is not there yet. */
  private icon(it: Item, size: number, tick: number): Bitmap | null {
    const items = this.source.items();
    if (!items) return null;
    const parts = this.parts(it);
    let key = `${size}`;
    for (const part of parts) {
      key += `;${part.index},${part.tints.join('.')},${part.at?.join(' ') ?? ''},${this.textures(part).map(t => (t?.frames ? frameAt(t, tick) : '')).join('')}`;
      if (part.special) key += JSON.stringify([part.special, it.skin, it.banner, it.dye]);
    }
    const known = this.icons.get(key);
    if (known !== undefined) return known;
    this.waiting = false;
    const out = render(this.placed(items, parts, it, tick, 'gui'), scaled(size), size, size, parts[0]?.model.front ? 'front' : 'side');
    if (this.waiting) return out;
    if (this.icons.size >= KEPT) this.icons.clear();
    this.icons.set(key, out);
    return out;
  }

  /** The faces of a stack in a figure's hand: blocks from where the hand holds it, y up. What is not loaded yet is missing. */
  inHand(it: Item, left: boolean, tick: number): Quad[] {
    const items = this.source.items(), context = left ? 'thirdperson_lefthand' : 'thirdperson_righthand';
    return items ? this.placed(items, resolveItem(items, it, { ...this.place(), context }), it, tick, context) : [];
  }

  /** The faces of all parts, each with its own transform for the place: they share one picture and one depth. */
  private placed(items: ItemsFile, parts: readonly ItemPart[], it: Item, tick: number, context: ItemContext): Quad[] {
    return parts.flatMap((part) => {
      const m = displayMatrix(items, part, context, context.endsWith('_lefthand')), place = part.special ? product(m, scaled(1 / 16)) : m;
      const own = part.special ? this.special(part.special, it) : this.model(part, tick, context !== 'gui');
      return own.map(q => ({ ...q, pos: q.pos.map(c => apply(place, c)) }));
    });
  }

  private get<T>(v: T | null | undefined): T | null { if (v === null || v === undefined) { this.waiting = true; return null; } return v; }

  /** Quads of a flat picture (`thick`: seen from all sides) or of boxes, in blocks. */
  private model(part: ItemPart, tick: number, thick: boolean): Quad[] {
    const { model, tints } = part, items = this.source.items()!, out: Quad[] = [];
    const ofBlocks = model.block !== undefined || !!model.blockTextures, blocks = ofBlocks ? this.get(this.source.blocks()) : null;
    if (ofBlocks && !blocks) return out;
    const list = ofBlocks ? blocks!.textures : items.textures;
    const texels = (n: number): Texels | null => {
      const t = list[n];
      return t ? this.get(ofBlocks ? this.source.blockTexture(t, frameAt(t, tick)) : this.source.itemTexture(t, frameAt(t, tick))) : null;
    };
    if (model.flat) {
      model.flat.forEach((n, layer) => {
        const tex = texels(n), z = 8.49 / 16;
        if (tex && thick) out.push(...slab(tex, tints[layer] ?? 0xffffff));
        else if (tex) out.push({ pos: [[0, 1, z], [0, 0, z], [1, 0, z], [1, 1, z]], uv: [[0, 0], [0, 1], [1, 1], [1, 0]], tex, tint: tints[layer] ?? 0xffffff, cull: false, blend: true });
      });
      return out;
    }
    const elements = model.block !== undefined ? blocks!.models[model.block]?.elements : model.boxes;
    for (const q of elements ? bakeModel({ elements }, { model: 0 }) : []) {
      const tex = texels(q.texture);
      if (tex) out.push({ pos: q.pos, uv: q.uv, tex, tint: q.tint < 0 ? 0xffffff : tints[q.tint] ?? 0xffffff, cull: true, blend: q.layer === 2 });
    }
    return out;
  }

  /** A shield's cloth in its colours, as the one in a hand has it (render/entity/cloths.ts). */
  private painted(picture: (name: string) => Texels | null, banner: NonNullable<Item['banner']>): Texels | null {
    const ground = picture('shield_base'), game = this.game();
    if (!ground) return null;
    const px = ground.px.slice(), bytes = (a: Uint32Array): Uint8ClampedArray => new Uint8ClampedArray(a.buffer, a.byteOffset, a.byteLength), cloth = game < 15 ? bytes(ground.px) : undefined;
    for (const [name, dye] of [['base', banner.base ?? 'white'] as const, ...(banner.patterns ?? []).slice(0, 16)]) {
      const over = picture(bare(name));
      if (over?.px.length === px.length) lay(bytes(px), bytes(over.px), dyeRgb(dye, game), cloth);
    }
    return { px, w: ground.w, h: ground.h };
  }

  /** Quads of what has an entity's model, in pixels with y down. */
  private special(s: SpecialModel, it: Item): Quad[] {
    const e = this.get(this.source.entities());
    if (!e) return [];
    const model = (look: BlockLook | undefined, name: string, when: Record<string, string>, o: { tex?: Texels | null; tint?: number; blend?: boolean } = {}): Quad[] => {
      const use = look?.models[name], rule = look && pick(look.rules, when, name), tree = use && e.trees[use.tree];
      const tex = o.tex !== undefined ? o.tex : rule?.tex === undefined ? null : this.get(this.source.entityTexture(rule.tex));
      return tree && tex ? treeQuads(tree, tex, { tint: o.tint, blend: o.blend, cull: use.draw?.endsWith('_cull') || use.draw === 'solid' }) : [];
    };
    const { blocks } = e, field = (k: string): string | undefined => { const v = (s as Record<string, unknown>)[k]; return typeof v === 'string' ? v : undefined; };
    /** Patterns of a banner's cloth: each a grey picture in its dye's colour. */
    const cloth = (look: BlockLook | undefined, name: string, base: string): Quad[] => [
      ...model(look, name, { pattern: 'base' }, { tint: DYES[base] ?? 0xffffff, blend: true }),
      ...(it.banner?.patterns ?? []).slice(0, 16).flatMap(([pattern, dye]) => model(look, name, { pattern: bare(pattern) }, { tint: DYES[dye] ?? 0xffffff, blend: true })),
    ];
    switch (s.kind) {
      case 'chest': { const type = field('type') ?? 'single'; return model(blocks.chest, type, { type, material: field('material') ?? 'normal' }); }
      case 'bed': return model(blocks.bed, field('part') ?? 'head', { color: field('color') ?? 'red' });
      case 'shulker_box': return model(blocks.shulker_box, 'main', field('color') ? { color: field('color')! } : {});
      case 'conduit': return model(blocks.conduit, 'shell', {});
      case 'decorated_pot': return [...model(blocks.decorated_pot, 'base', {}), ...model(blocks.decorated_pot, 'sides', {})];
      case 'copper_golem_statue': return model(blocks.copper_golem_statue, field('pose') ?? 'standing', { weathering: field('weathering') ?? 'unaffected' });
      case 'head': {
        const type = field('type') ?? 'player';
        return model(blocks.head, type, { type }, type === 'player' ? { tex: this.get(this.source.skin(it.skin)) } : {});
      }
      case 'banner': return [...model(blocks.banner, 'standing', {}), ...cloth(blocks.banner, 'standing_flag', it.banner?.base ?? field('color') ?? 'white')];
      case 'shield': case 'trident': {
        const tree = e.trees[e.layers[`${s.kind}#main`]];
        /** By its name now, or the one before 1.13. */
        const picture = (name: string): Texels | null => {
          const at = e.textures.findIndex(t => t.name === `entity/${s.kind}/${name}` || t.name === `entity/${name}`);
          return at < 0 ? null : this.get(this.source.entityTexture(at));
        };
        const tex = s.kind === 'trident' ? picture('trident') : it.banner ? this.painted(picture, it.banner) : picture('shield_base_nopattern');
        return tree && tex ? treeQuads(tree, tex) : [];
      }
      default: return [];
    }
  }
}

function used(elements: ReadonlyArray<{ faces: Record<string, { tex: number } | undefined> }>): number[] {
  const out = new Set<number>();
  for (const e of elements) for (const f of Object.values(e.faces)) if (f) out.add(f.tex);
  return [...out];
}

/** The first rule that fits: every condition it names has the value given (or `true`, which nothing here is). */
function pick(rules: readonly Rule[], when: Record<string, string>, model: string): Rule | undefined {
  return rules.find(r => (r.model === undefined || r.model === model) && Object.entries(r.when ?? {}).every(([k, v]) => when[k] === v));
}

/** How often the pattern repeats over the item texture, and the part of that one picture is (16 of about 1024 texels). */
const GLINT_SCALE = 8, GLINT_SHARE = 1 / 64;

/** The icon with the glint over it: the pattern moves with the bot's ticks, and is added where the icon has a pixel. */
function shimmer(icon: Bitmap, glint: Texels, tick: number, game: number): Bitmap {
  const out = bitmap(icon.width, icon.height), to = pixels(out), from = pixels(icon), ms = (tick >> 1) * 100;
  // one pass since 1.15, two in purple before
  const passes = game >= 15 ? [pass(Math.PI / 18, -((ms * 4) % 110000) / 110000, ((ms * 4) % 30000) / 30000, 0.75, 0.75, 0.75)]
    : [pass(-50 * (Math.PI / 180), (ms % 3000) / 3000, 0, 0.5, 0.25, 0.8), pass(10 * (Math.PI / 180), -(ms % 4873) / 4873, 0, 0.5, 0.25, 0.8)];
  const k = (GLINT_SCALE * GLINT_SHARE) / icon.width;
  for (let y = 0, i = 0; y < icon.height; y++) {
    for (let x = 0; x < icon.width; x++, i++) {
      const c = from[i];
      if (!(c >>> 24)) continue;
      let r = c & 255, g = (c >>> 8) & 255, b = (c >>> 16) & 255;
      for (const t of passes) {
        const u = t.cos * x * k - t.sin * y * k + t.u, v = t.sin * x * k + t.cos * y * k + t.v;
        const s = blurred(glint, u, v), add = (a: number, f: number) => { const l = (a / 255) * f; return l * l * 255; };
        r += add(s[0], t.r); g += add(s[1], t.g); b += add(s[2], t.b);
      }
      to[i] = ((c & 0xff000000) | (Math.min(255, Math.round(b)) << 16) | (Math.min(255, Math.round(g)) << 8) | Math.min(255, Math.round(r))) >>> 0;
    }
  }
  return out;
}

const pass = (angle: number, u: number, v: number, r: number, g: number, b: number) => ({ cos: Math.cos(angle), sin: Math.sin(angle), u, v, r, g, b });
const sample: [number, number, number] = [0, 0, 0];

/** A repeated texture between its texels. */
function blurred(t: Texels, u: number, v: number): readonly [number, number, number] {
  const x = (u - Math.floor(u)) * t.w - 0.5, y = (v - Math.floor(v)) * t.h - 0.5, x0 = Math.floor(x), y0 = Math.floor(y), fx = x - x0, fy = y - y0;
  sample[0] = sample[1] = sample[2] = 0;
  for (let j = 0; j < 2; j++) {
    for (let i = 0; i < 2; i++) {
      const c = t.px[((y0 + j + t.h) % t.h) * t.w + ((x0 + i + t.w) % t.w)], f = (i ? fx : 1 - fx) * (j ? fy : 1 - fy);
      sample[0] += (c & 255) * f; sample[1] += ((c >>> 8) & 255) * f; sample[2] += ((c >>> 16) & 255) * f;
    }
  }
  return sample;
}
