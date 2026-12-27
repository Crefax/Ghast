/** The player in the inventory: the game's own model with the bot's skin, what it wears and holds, looking at the pointer. */
import type { EntitiesFile } from '../shared/entity-data.js';
import type { Item } from '../shared/protocol2.js';
import { bare } from './components.js';
import { itemEntry } from './itemmodel.js';
import type { ItemSource } from './icons.js';
import { swap, type Bitmap } from './raster.js';
import { apply, moved, partPlaces, product, render, scaled, treeQuads, turned, type PartPose, type Quad, type Texels } from './solid.js';

/** Pixels of the model from the soles to the middle of the box around it, 1/16 block. */
const MIDDLE = 14.4 + 1, SOLES = 24.016;
const DEGREE = Math.PI / 180;

export interface FigureLook {
  slim: boolean;
  skin: Texels;
  /** Boots, leggings, chestplate, helmet. */
  worn: ReadonlyArray<Item | null>;
  /** What the right and the left hand hold (`ItemIcons.inHand`). */
  held: readonly [right: readonly Quad[], left: readonly Quad[]];
  /** How far the pointer is from its eyes: to the right and down, GUI pixels. */
  right: number; down: number;
}

const PIECES = ['boots', 'leggings', 'chestplate', 'helmet'] as const;

function armour(e: EntitiesFile, source: ItemSource, it: Item, piece: (typeof PIECES)[number], pose: Record<string, PartPose>): Quad[] {
  const items = source.items(), look = e.entities.player, extra = look?.extras?.find(x => x.kind === 'armor'), use = extra?.models?.[piece];
  const place = piece === 'leggings' ? 'humanoid_leggings' : 'humanoid';
  const worn = items?.wear[itemEntry(items, it)], layers = worn && e.equipment[worn[1]]?.[place], tree = use && e.trees[use.tree];
  if (!layers || !tree) return [];
  const out = layers.flatMap((l) => {
    const tint = l.dye === undefined ? 0xffffff : it.dye ?? l.dye, tex = tint === null ? null : source.entityTexture(l.tex);
    return tex ? treeQuads(tree, tex, { tint: tint!, pose }) : [];
  });
  const trim = trimOf(e, source, it, place, worn[1]);
  return trim ? [...out, ...treeQuads(tree, trim, { pose })] : out;
}

const trimmed = new WeakMap<Texels, Map<readonly number[], Texels>>();

/** The picture of a piece's trim: a grey one, its shades swapped for the colours of the material. */
function trimOf({ trims }: EntitiesFile, source: ItemSource, it: Item, place: string, asset: string): Texels | null {
  if (!it.trim || !trims) return null;
  const at = trims.patterns[bare(it.trim.pattern)]?.tex[place], name = bare(it.trim.material), palette = trims.palettes[trims.darker[asset]?.[name] ?? name];
  const grey = at === undefined || !palette ? null : source.entityTexture(at);
  if (!grey) return null;
  const known = trimmed.get(grey) ?? new Map<readonly number[], Texels>();
  let out = known.get(palette);
  if (!out) {
    const to = new Map(trims.key.map((k, i) => [k, palette[i]]));
    out = { ...grey, px: grey.px.map((c) => { const p = to.get(swap(c) & 0xffffff); return p === undefined ? c : ((c & 0xff000000) | (swap(p) & 0xffffff)) >>> 0; }) };
    known.set(palette, out);
    trimmed.set(grey, known);
  }
  return out;
}

/** The figure in a box of `w` × `h` GUI pixels, `scale` screen pixels each; null while its model is loaded. */
export function drawFigure(source: ItemSource, look: FigureLook, w: number, h: number, scale: number): Bitmap | null {
  const e = source.entities(), entity = e && (e.entities[look.slim ? 'player_slim' : 'player'] ?? e.entities.player), use = entity?.models.adult, tree = use && e!.trees[use.tree];
  if (!tree) return null;
  const yaw = Math.atan(look.right / 40), pitch = Math.atan(look.down / 40);
  // the body turns by 20 degrees at most per step of the arc, the head by as much again; the arms hang a little out, one that holds something is raised
  const pose: Record<string, PartPose> = { head: { rot: [pitch * 20 * DEGREE, -yaw * 20 * DEGREE, 0] } };
  const hands = [['right_arm', 1, look.held[0]], ['left_arm', -1, look.held[1]]] as const;
  for (const [name, side, held] of hands) pose[name] = { rot: [held.length ? -Math.PI / 10 : 0, 0, side * 0.05] };
  const quads = [...treeQuads(tree, look.skin, { pose }), ...look.worn.flatMap((it, i) => (it ? armour(e!, source, it, PIECES[i], pose) : []))];
  const places = partPlaces(tree, pose);
  for (const [name, side, held] of hands) {
    const arm = places[tree.parts.findIndex(p => p.name === name)];
    if (!held.length || !arm) continue;
    // from the shoulder to the fist, the item upright in it; blocks to pixels
    const m = product(moved(look.slim ? side * 0.5 : 0, 0, 0), arm, turned(0, -Math.PI / 2), turned(1, Math.PI), moved(side, 2, -10), scaled(16));
    for (const q of held) quads.push({ ...q, pos: q.pos.map(c => apply(m, c)) });
  }
  const k = (30 / 16) * scale, upright = scaled(-1, -1, 1);
  const m = product(scaled(k), moved(0, -MIDDLE, 0), turned(0, pitch * 20 * DEGREE), turned(1, Math.PI + yaw * 20 * DEGREE), upright, moved(0, -SOLES, 0));
  return render(quads, m, Math.round(w * scale), Math.round(h * scale), 'figure');
}
