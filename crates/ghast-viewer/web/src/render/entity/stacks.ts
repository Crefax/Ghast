/**
 * Draws a stack of items in some place: in a hand, on a head, on the ground, in a frame. Which models it has says
 * ui/itemmodel.ts; here they become meshes with their transforms, kept for as long as the stack is the same object.
 */
import type { ItemContext, ItemNode, ItemsFile } from '../../shared/item-data.js';
import type { Item } from '../../shared/protocol2.js';
import { displayMatrix, itemEntry, resolveItem, type ItemPart, type ItemPlace } from '../../ui/itemmodel.js';
import { GLINT, WHITE, rgba } from './batch.js';
import type { BlockFacts } from './blockfacts.js';
import { apply, mat34, multiply } from './m34.js';
import type { Canvas } from './print.js';
import type { Mat34 } from './rig.js';
import type { Shape, Shapes } from './shapes.js';
import type { Specials } from './specials.js';
import { plain } from './uses.js';

/** One model of a stack, ready to be drawn after the matrix of its place. */
interface Ready { part: ItemPart; shape: Shape; tints: number[]; m: Mat34 }
/** `low`, `high`: how far it reaches after its transforms, blocks. */
export interface Arranged { parts: Ready[]; glint: boolean; /** Its height on the ground (`ground`'s scale). */ lift: number; low: [number, number, number]; high: [number, number, number] }

/** What may change while a stack stays the same: with what its holder does, and by itself. */
const BY_USE = new Set(['using_item', 'fishing_rod/cast', 'use_duration', 'use_cycle', 'crossbow/pull', 'main_hand']), BY_ITSELF = new Set(['compass', 'time', 'cooldown', 'context_dimension', 'local_time']);

/** Whether a tree looks different from time to time: 0 never, 1 with what its holder does, 2 by itself. */
export function moves(n: ItemNode | undefined, depth = 0): 0 | 1 | 2 {
  if (n === undefined || typeof n === 'number' || depth > 32) return 0;
  const most = (list: ReadonlyArray<ItemNode | undefined>, property?: string): 0 | 1 | 2 => {
    let m: 0 | 1 | 2 = property === undefined ? 0 : BY_ITSELF.has(property) ? 2 : BY_USE.has(property) ? 1 : 0;
    for (const x of list) { const k = moves(x, depth + 1); if (k > m) m = k; }
    return m;
  };
  switch (n.type) {
    case 'composite': return most(n.models);
    case 'condition': return most([n.on_true, n.on_false], n.property);
    case 'select': return most([...n.cases.map((c) => c.model), n.fallback], n.property);
    case 'range_dispatch': return most([...n.entries.map((e) => e.model), n.fallback], n.property);
    default: return 0;
  }
}

/** Potions glitter by their effect before 26.x. */
const POTION = /^(splash_|lingering_)?potion$/;
export function glitters(items: ItemsFile, it: Item): boolean {
  if (it.glint !== undefined) return it.glint;
  const id = plain(it.id), { foil } = items;
  return foil.includes(itemEntry(items, it)) || foil.includes(`${id}:${it.damage ?? 0}`) || foil.includes(id) || (items.potionFoil === true && POTION.test(id) && it.brew !== undefined && !/^(water|mundane|thick|awkward)$/.test(plain(it.brew)));
}

const UNIT = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];
const HAND: ItemContext[] = ['thirdperson_righthand', 'thirdperson_lefthand', 'firstperson_righthand', 'firstperson_lefthand'];
/** Column-major 4 × 4 to three rows of four. */
const rows = (m: ArrayLike<number>): Mat34 => Float32Array.of(m[0], m[4], m[8], m[12], m[1], m[5], m[9], m[13], m[2], m[6], m[10], m[14]);

export class Stacks {
  private readonly known = new WeakMap<Item, { moves: 0 | 1 | 2; sets: Map<string, Arranged> }>();
  private readonly m = mat34();
  /** What everyone sees alike: the time of day, the dimension, compass needles. */
  world: Pick<ItemPlace, 'dimension' | 'time' | 'needle'> = {};

  constructor(private readonly shapes: Shapes, private readonly specials: Specials, readonly items: ItemsFile) {}

  get facts(): BlockFacts { return this.shapes.facts; }

  /** The models of a stack in a place. */
  arrange(it: Item, place: ItemPlace): Arranged {
    let k = this.known.get(it);
    if (!k) {
      const name = itemEntry(this.items, it);
      this.known.set(it, k = { moves: moves(Object.hasOwn(this.items.items, name) ? this.items.items[name] : 0), sets: new Map() });
    }
    if (k.moves === 2 || (k.moves === 1 && place.using)) return this.make(it, { ...this.world, ...place });
    // (at rest only a line that is out and the side of the hand count)
    const key = k.moves ? `${place.context}${place.cast ? '!' : ''}${place.mainHand === 'left' ? '<' : ''}` : place.context;
    let s = k.sets.get(key);
    if (!s) k.sets.set(key, s = this.make(it, { ...this.world, ...place }));
    return s;
  }

  private make(it: Item, place: ItemPlace): Arranged {
    const { items } = this, context = place.context === 'none' ? 'fixed' : place.context, left = context.endsWith('lefthand');
    const low: Arranged['low'] = [Infinity, Infinity, Infinity], high: Arranged['high'] = [-Infinity, -Infinity, -Infinity];
    const parts = resolveItem(items, it, place).map((part): Ready => {
      const bare = place.context === 'none', m = bare ? rows(part.at ?? UNIT) : rows(displayMatrix(items, part, context, left)), shape = this.shapes.item(part.index);
      // (of a special model only its block counts, before it is put in there)
      const [from, to, space] = part.special ? [[0, 0, 0], [1, 1, 1], bare ? m : rows(displayMatrix(items, { ...part, at: undefined }, context, left))] : [shape.low, shape.high, m];
      if (shape.pieces.length || part.special) for (let i = 0; i < 8; i++) {
        const p = apply(space, i & 1 ? to[0] : from[0], i & 2 ? to[1] : from[1], i & 4 ? to[2] : from[2]);
        for (let a = 0; a < 3; a++) { low[a] = Math.min(low[a], p[a]); high[a] = Math.max(high[a], p[a]); }
      }
      return { part, shape, tints: part.tints.map((t) => rgba(t)), m };
    });
    if (low[0] > high[0]) { low.fill(0); high.fill(0); }
    return { parts, glint: glitters(items, it), lift: items.displays[parts[0]?.part.model.display ?? 0]?.ground?.[7] ?? 1, low, high };
  }

  /** Draws it; `m` leads from the place (what `ItemDisplay` says comes before the transform) to the picture. */
  draw(c: Canvas, it: Item, place: ItemPlace, m: Mat34): void { this.show(c, it, this.arrange(it, place), m); }

  show(c: Canvas, it: Item, set: Arranged, m: Mat34): void {
    for (const { part, shape, tints, m: own } of set.parts) {
      const at = multiply(this.m, m, own);
      if (part.special) { this.specials.item(c, part.special, it, at, set.glint); continue; }
      if (shape.pieces.length) this.shape(c, shape, at, tints, set.glint ? GLINT.ITEM : GLINT.NONE);
    }
  }

  /** Draws a shape; `tints` as `rgba()`. */
  shape(c: Canvas, shape: Shape, m: Mat34, tints: readonly number[] = [], glint: number = GLINT.NONE, terrain = false): void {
    const base = c.at(m), was = c.block, tint = c.tint;
    c.glint = glint;
    for (const p of shape.pieces) {
      if (p.glow > was) c.block = p.glow;
      if (tint === WHITE) c.tint = p.tint >= 0 ? tints[p.tint] ?? WHITE : WHITE;
      c.putBlocks(p.mesh, base, p.sheet, p.blend ? 'translucent_cull' : terrain ? 'block' : 'cutout_cull');
      c.block = was; c.tint = tint;
    }
    c.glint = GLINT.NONE;
  }

  /** A block as it is in a hand or on a cart; `terrain`: shaded as in the world. */
  block(c: Canvas, state: number, m: Mat34, terrain = false): void {
    const { facts } = this.shapes, shape = this.shapes.block(state);
    if (!shape.pieces.length) { this.solidOnes(c, state, m); return; }
    this.shape(c, shape, m, shape.pieces.some((p) => p.tint >= 0) ? [0, 1, 2, 3].map((i) => rgba(facts.tint(state, i))) : undefined, GLINT.NONE, terrain);
  }

  /** The frame of an item frame, its block's corner at `m`; `wide`: with a map, `glow`: a glowing one. */
  frame(c: Canvas, m: Mat34, wide: boolean, glow: boolean): void { this.shape(c, this.shapes.frame(wide, glow), m, [rgba(0x8a5a3c)]); }

  /** Draws a block that is a model where it stands (fixtures.ts); false: it is none. */
  fixed: ((c: Canvas, state: number, m: Mat34) => boolean) | null = null;

  /** Blocks without a mesh of their own: as they stand, or as the item that is them. */
  private solidOnes(c: Canvas, state: number, m: Mat34): void {
    const { facts } = this.shapes, name = facts.name(state);
    if (!name || name === 'air' || this.fixed?.(c, state, m)) return;
    const id = facts.legacy ? `minecraft:${name}` : `minecraft:${name.replace('_wall_', '_').replace(/^wall_/, '')}`;
    let it = this.asItem.get(state);
    if (!it) this.asItem.set(state, it = { id, ...(facts.legacy ? { damage: state & 15 } : {}) });
    const set = this.arrange(it, { context: 'none' });
    if (set.parts.some((p) => p.part.special)) this.show(c, it, set, m);
  }
  private readonly asItem = new Map<number, Item>();

  /** In a hand: the arm's side decides the transform. */
  static context(first: boolean, left: boolean): ItemContext { return HAND[(first ? 2 : 0) + (left ? 1 : 0)]; }
}
