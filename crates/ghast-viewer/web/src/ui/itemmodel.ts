/**
 * Which models a stack draws: the item trees of shared/item-data.ts worked out for one stack, one holder and one place.
 * No GL and no DOM: the icons of the 2D side use it, the renderer of things in hands can.
 */
import type {
  ItemConditionNode, ItemContext, ItemMatrix, ItemModel, ItemNode, ItemRangeNode, ItemSelectNode, ItemTint, ItemTransform, ItemsFile, SpecialModel,
} from '../shared/item-data.js';
import type { Item } from '../shared/protocol2.js';
import { mat4, type Mat4 } from '../math.js';
import { bare } from './components.js';
import { moved, product, scaled, turned } from './solid.js';
import type { OldStack } from './state.js';

/** Who holds the stack, and where it is seen. Everything has a value for "nobody, in a slot". */
export interface ItemPlace {
  context: ItemContext | 'none';
  /** Ticks it has been used for, and that are left. */
  using?: number; left?: number;
  mainHand?: 'left' | 'right';
  /** The line of a fishing rod is out. */
  cast?: boolean;
  /** `overworld`, … */
  dimension?: string;
  /** 0..1: the sun's angle, 0 at noon; the compass needle by target (`spawn`, `lodestone`, `recovery`); what is left of the cooldown. */
  time?: number;
  needle?(target: string): number;
  cooldown?: number;
  /** 0xRRGGBB of the holder's team. */
  team?: number;
}

/** One thing to draw. */
export interface ItemPart {
  /** What it draws, or with `special` only the base: transforms, light, particle. */
  model: ItemModel;
  /** Its number in `ItemsFile.models`. */
  index: number;
  special?: SpecialModel;
  /** 0xRRGGBB by the faces' tint number. */
  tints: number[];
  /** Goes on the model after the transform of the place. */
  at?: ItemMatrix;
}

/** Trees are short; one that is not is not the game's. */
const MAX_DEPTH = 32;

/** The name of a stack's entry in `ItemsFile.items`. */
export function itemEntry(items: ItemsFile, it: Item): string {
  // (`#351`: only the number is known, from the messages of revision 1)
  const id = bare(it.id).replace(/^#/, ''), { ids } = items, { drawn } = it as OldStack;
  if (ids && drawn) return ids[drawn] ?? ids[drawn.split(':')[0]] ?? id;
  if (ids) return ids[`${id}:${it.damage ?? 0}`] ?? ids[id] ?? id;
  return it.model !== undefined && Object.hasOwn(items.items, bare(it.model)) ? bare(it.model) : id;
}

export function resolveItem(items: ItemsFile, it: Item, place: ItemPlace): ItemPart[] {
  const name = itemEntry(items, it), out: ItemPart[] = [];
  walk(items, it, place, Object.hasOwn(items.items, name) ? items.items[name] : 0, out, 0);
  return out;
}

function walk(items: ItemsFile, it: Item, place: ItemPlace, node: ItemNode, out: ItemPart[], depth: number): void {
  if (depth > MAX_DEPTH) return;
  const go = (n: ItemNode | undefined) => walk(items, it, place, n ?? 0, out, depth + 1);
  const model = (n: number) => { const index = items.models[n] ? n : 0; return { model: items.models[index], index }; };
  if (typeof node === 'number') { out.push({ ...model(node), tints: [] }); return; }
  switch (node.type) {
    case 'model': out.push({ ...model(node.model), tints: (node.tints ?? []).map(t => tintOf(items, it, place, t)), at: node.at }); break;
    case 'special': out.push({ ...model(node.base), special: node.special, tints: [], at: node.at }); break;
    case 'composite': node.models.forEach(go); break;
    case 'condition': go(holds(it, place, node) ? node.on_true : node.on_false); break;
    case 'select': { const v = selected(it, place, node); go(node.cases.find(c => v !== undefined && c.when.includes(v))?.model ?? node.fallback); break; }
    case 'range_dispatch': {
      const v = measured(it, place, node) * (node.scale ?? 1);
      let entry = node.fallback;
      for (const e of node.entries) if (e.threshold <= v) entry = e.model;
      go(entry);
      break;
    }
    default: break; // `empty`, and a bundle's selected item: nobody points at one here
  }
}

/** The lists of `custom_model_data`; the number of older versions is the first of its floats. */
function custom(it: Item): { floats?: number[]; flags?: boolean[]; strings?: string[]; colors?: number[] } {
  return typeof it.cmd === 'number' ? { floats: [it.cmd] } : it.cmd ?? {};
}

function holds(it: Item, place: ItemPlace, n: ItemConditionNode): boolean {
  switch (n.property) {
    case 'using_item': return (place.using ?? 0) > 0;
    case 'fishing_rod/cast': return !!place.cast;
    case 'broken': return !!it.max && (it.damage ?? 0) >= it.max - 1;
    case 'damaged': return !!it.max && (it.damage ?? 0) > 0;
    case 'splash': return ((it.damage ?? 0) & 0x4000) !== 0;
    case 'custom_model_data': return !!custom(it).flags?.[Number(n.index) || 0];
    case 'has_component': {
      const has: Record<string, unknown> = { custom_name: it.name, enchantments: it.ench, dyed_color: it.dye, trim: it.trim, lore: it.lore, map_id: it.map, charged_projectiles: it.charged };
      const c = bare(String(n.component));
      return Object.hasOwn(has, c) && has[c] !== undefined;
    }
    default: return false;
  }
}

function selected(it: Item, place: ItemPlace, n: ItemSelectNode): string | undefined {
  switch (n.property) {
    case 'display_context': return place.context;
    case 'charge_type': return !it.charged ? 'none' : /firework/.test(it.charged) ? 'rocket' : 'arrow';
    case 'trim_material': return it.trim && bare(it.trim.material);
    case 'main_hand': return place.mainHand ?? 'right';
    case 'context_dimension': return place.dimension;
    case 'custom_model_data': return custom(it).strings?.[Number(n.index) || 0];
    case 'local_time': {
      const d = new Date(), two = (v: number) => String(v).padStart(2, '0');
      return n.pattern?.replace(/MM/g, two(d.getMonth() + 1)).replace(/dd/g, two(d.getDate())).replace(/HH/g, two(d.getHours())).replace(/mm/g, two(d.getMinutes()));
    }
    default: return undefined;
  }
}

function measured(it: Item, place: ItemPlace, n: ItemRangeNode): number {
  switch (n.property) {
    case 'use_duration': return (n.remaining ? place.left : place.using) ?? 0;
    case 'use_cycle': return place.left ? place.left % (n.period ?? 1) : 0;
    case 'crossbow/pull': {
      const quick = it.ench?.find(([id]) => bare(id) === 'quick_charge')?.[1] ?? 0;
      return it.charged ? 0 : (place.using ?? 0) / Math.max(1, 25 - 5 * quick);
    }
    case 'compass': return place.needle?.(n.target ?? 'spawn') ?? 0;
    case 'time': return place.time ?? 0;
    case 'damage': return n.normalize === false ? it.damage ?? 0 : it.max ? (it.damage ?? 0) / it.max : 0;
    case 'count': return it.count ?? 1;
    case 'cooldown': return place.cooldown ?? 0;
    case 'custom_model_data': return custom(it).floats?.[Number(n.index) || 0] ?? 0;
    default: return 0;
  }
}

/** What a potion is of, as `ItemsFile.potions` names it: by the low bits of the metadata in 1.8.9. */
function brewOf(it: Item): string { return it.brew === undefined ? String((it.damage ?? 0) & 15) : bare(it.brew); }

/** The colour of a potion: its own, or that of what it is of. */
export function brewColor(items: ItemsFile, it: Item): number | undefined {
  const brew = brewOf(it), of = (name: string) => (Object.hasOwn(items.potions, name) ? items.potions[name] : undefined);
  return it.potion ?? of(brew) ?? of(brew.replace(/^(long|strong)_/, ''));
}

/** A potion that does something. */
export function hasBrew(items: ItemsFile, it: Item): boolean {
  return /potion$/.test(it.id) && !/^(water|awkward|mundane|thick)$/.test(brewOf(it)) && brewColor(items, it) !== undefined;
}

function tintOf(items: ItemsFile, it: Item, place: ItemPlace, t: ItemTint): number {
  if (typeof t === 'number') return t & 0xffffff;
  let c: number | undefined;
  switch (t.type) {
    case 'dye': c = it.dye; break;
    case 'potion': c = brewColor(items, it); break;
    case 'team': c = place.team; break;
    case 'custom_model_data': c = custom(it).colors?.[t.index ?? 0]; break;
    case 'spawn_egg': {
      const id = bare(it.id).replace(/_spawn_egg$/, ''), egg = items.eggs?.[id] ?? items.eggs?.[String(it.damage ?? 0)];
      c = egg?.[t.index ?? 0];
      break;
    }
  }
  return (c ?? t.default) & 0xffffff;
}

const RAD = Math.PI / 180;

/** The matrix of a model (0..1 per block) in a place; `left`: in the left hand, which mirrors it. */
export function displayMatrix(items: ItemsFile, part: ItemPart, context: ItemContext, left = false): Mat4 {
  const d = items.displays[part.model.display ?? 0] ?? {};
  const right = context.replace('_lefthand', '_righthand') as ItemContext, t: ItemTransform | undefined = d[context] ?? d[right];
  const at = part.at ? new Float32Array(part.at) : mat4(), middle = moved(-0.5, -0.5, -0.5);
  if (!t) return product(middle, at);
  const [rx, ry, rz, tx, ty, tz, sx, sy, sz] = t, k = left ? -1 : 1;
  return product(moved(k * tx, ty, tz), turned(0, rx * RAD), turned(1, k * ry * RAD), turned(2, k * rz * RAD), scaled(sx, sy, sz), middle, at);
}
