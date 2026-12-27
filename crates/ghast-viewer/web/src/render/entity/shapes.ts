/**
 * Blocks and items as meshes for the batch: block states as they look alone, block models, flat items with their edges.
 * A shape has a mesh per tint number and way of drawing, since a tint belongs to an instance. Lengths are blocks, 0..1.
 */
import type { BlockElement, BlockModel } from '../../shared/data.js';
import { FLAT_ITEM, type ItemModel, type ItemsFile } from '../../shared/item-data.js';
import { bakeModel, type BakedQuad } from '../../world/bake.js';
import { BLOCK_SHEET, ITEM_SHEET, type Batch, type Mesh } from './batch.js';
import type { BlockFacts } from './blockfacts.js';
import { VertexWriter } from './rig.js';

export type V3 = [number, number, number];
/** `tint`: the number of the colour it is multiplied with, -1 for none. `glow`: light of its own. */
export interface Piece { mesh: Mesh; sheet: number; blend: boolean; tint: number; glow: number }
export interface Shape { pieces: Piece[]; low: V3; high: V3 }
export const NOTHING: Shape = { pieces: [], low: [0, 0, 0], high: [0, 0, 0] };

/** A face on its way into a mesh. */
export interface Face { pos: V3[]; uv: Array<[number, number]>; normal: V3; tex: number; tint: number; blend: boolean; glow: number }

/** What a flat item's texture has: whether a texel can be seen, in any of its frames. */
export type Seen = (x: number, y: number) => boolean;

/** Faces of a flat item's layer of n × n texels, by the rule at `FLAT_ITEM`. `out`: how far it stands out, 0..16. */
export function flatFaces(seen: Seen, n: number, out = 0): Array<Pick<Face, 'pos' | 'uv' | 'normal'>> {
  const faces: Array<Pick<Face, 'pos' | 'uv' | 'normal'>> = [], px = 1 / n, e = out / 16, back = FLAT_ITEM.back / 16 - e, front = FLAT_ITEM.front / 16 + e, z0 = 7.5 / 16 - e, z1 = 8.5 / 16 + e;
  faces.push(
    { pos: [[-e, 1 + e, front], [-e, -e, front], [1 + e, -e, front], [1 + e, 1 + e, front]], uv: [[0, 0], [0, 1], [1, 1], [1, 0]], normal: [0, 0, 1] },
    { pos: [[1 + e, 1 + e, back], [1 + e, -e, back], [-e, -e, back], [-e, 1 + e, back]], uv: [[1, 0], [1, 1], [0, 1], [0, 0]], normal: [0, 0, -1] },
  );
  const at = (x: number, y: number): boolean => x >= 0 && y >= 0 && x < n && y < n && seen(x, y);
  /** Runs of texels along one line that have an edge there. */
  const runs = (edge: (i: number) => boolean, face: (from: number, to: number) => void): void => {
    for (let i = 0; i < n; i++) if (edge(i)) { const from = i; while (i + 1 < n && edge(i + 1)) i++; face(from, i + 1); }
  };
  const trim = out ? 0.01 * px : 0;
  for (let y = 0; y < n; y++) {
    const v0 = y * px + trim, v1 = (y + 1) * px - trim;
    runs((x) => at(x, y) && !at(x, y - 1), (a, b) => { const h = 1 - y * px + e; faces.push({ pos: [[a * px, h, z0], [a * px, h, z1], [b * px, h, z1], [b * px, h, z0]], uv: [[a * px, v0], [a * px, v1], [b * px, v1], [b * px, v0]], normal: [0, 1, 0] }); });
    runs((x) => at(x, y) && !at(x, y + 1), (a, b) => { const h = 1 - (y + 1) * px - e; faces.push({ pos: [[a * px, h, z1], [a * px, h, z0], [b * px, h, z0], [b * px, h, z1]], uv: [[a * px, v1], [a * px, v0], [b * px, v0], [b * px, v1]], normal: [0, -1, 0] }); });
  }
  for (let x = 0; x < n; x++) {
    const u0 = x * px + trim, u1 = (x + 1) * px - trim;
    // they look inwards: one sees the far edges, through the near ones
    runs((y) => at(x, y) && !at(x - 1, y), (a, b) => { const w = x * px - e; faces.push({ pos: [[w, 1 - a * px, z1], [w, 1 - b * px, z1], [w, 1 - b * px, z0], [w, 1 - a * px, z0]], uv: [[u0, a * px], [u0, b * px], [u1, b * px], [u1, a * px]], normal: [1, 0, 0] }); });
    runs((y) => at(x, y) && !at(x + 1, y), (a, b) => { const w = (x + 1) * px + e; faces.push({ pos: [[w, 1 - a * px, z0], [w, 1 - b * px, z0], [w, 1 - b * px, z1], [w, 1 - a * px, z1]], uv: [[u0, a * px], [u0, b * px], [u1, b * px], [u1, a * px]], normal: [-1, 0, 0] }); });
  }
  return faces;
}

const { max } = Math;
const sub = (a: V3, b: V3): V3 => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
function normalOf([a, b, c]: readonly V3[]): V3 {
  const u = sub(b, a), v = sub(c, a), n: V3 = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]], l = Math.hypot(...n) || 1;
  return [n[0] / l, n[1] / l, n[2] / l];
}
/** `layer` of the block goes before the face's own. */
const faceOf = (q: BakedQuad, layer?: number): Face => ({ pos: q.pos, uv: q.uv, normal: normalOf(q.pos), tex: q.texture, tint: q.tint, blend: (layer ?? q.layer) === 2, glow: q.glow });

export class Shapes {
  private readonly states = new Map<number, Shape>();
  private readonly ofItems = new Map<number, Shape>();
  private readonly models = new Map<number, Shape>();
  /** The items, their pixels, and the number of each of their textures on the GPU, once they are loaded. */
  items: { file: ItemsFile; pack: Uint8Array; numbers: ArrayLike<number> } | null = null;

  /** `numbers`: of the block textures on the GPU. */
  constructor(private readonly batch: Batch, readonly facts: BlockFacts, private readonly numbers: ArrayLike<number>) {}

  /** A block state without neighbours. Empty for what the entity renderer draws (chests, …). */
  block(state: number): Shape {
    let s = this.states.get(state);
    if (!s) this.states.set(state, s = this.ofState(state));
    return s;
  }

  private ofState(state: number): Shape {
    const { blocks, table } = this.facts, visual = state < table.count ? blocks.visuals[table.visual[state]] : undefined, layer = this.facts.info(state)?.layer, faces: Face[] = [];
    for (const part of visual ?? []) {
      const ref = blocks.refs[Array.isArray(part) ? part[0][0] : part], model = blocks.models[ref.model];
      if (model) faces.push(...bakeModel(model, ref).map((q) => faceOf(q, layer)));
    }
    return this.build(faces, BLOCK_SHEET, this.numbers);
  }

  /** A model of an item, by its number in `ItemsFile.models`. */
  item(index: number): Shape {
    let s = this.ofItems.get(index);
    if (!s) this.ofItems.set(index, s = this.ofItem(this.items?.file.models[index]));
    return s;
  }

  private ofItem(m: ItemModel | undefined): Shape {
    const { items } = this;
    if (!m || !items) return NOTHING;
    if (m.block !== undefined) {
      let s = this.models.get(m.block);
      if (!s) this.models.set(m.block, s = this.build(this.bake(this.facts.blocks.models[m.block]), BLOCK_SHEET, this.numbers));
      return s;
    }
    const [sheet, numbers, textures] = m.blockTextures ? [BLOCK_SHEET, this.numbers, this.facts.blocks.textures] as const : [ITEM_SHEET, items.numbers, items.file.textures] as const;
    if (m.boxes) return this.build(this.bake({ elements: m.boxes }), sheet, numbers);
    const faces: Face[] = [];
    (m.flat ?? []).forEach((tex, layer) => {
      const t = textures[tex], pack = m.blockTextures ? this.blockPack : items.pack;
      if (!t) return;
      let chain = 0;
      for (let s = t.size; s; s >>= 1) chain += s * s * 4;
      const frames = t.count ?? 1, seen: Seen = (x, y) => { for (let f = 0; f < frames; f++) if (pack[t.at + f * chain + (y * t.size + x) * 4 + 3]) return true; return false; };
      for (const f of flatFaces(seen, t.size, layer * 0.001)) faces.push({ ...f, tex, tint: layer, blend: t.alpha === 2, glow: 0 });
    });
    return this.build(faces, sheet, numbers);
  }
  /** Pixels of the block textures, for flat items made of them. */
  blockPack = new Uint8Array(0);

  /** An item frame, whose model belongs to no block. */
  frame(wide: boolean, glow: boolean): Shape {
    const key = (wide ? 1 : 0) + (glow ? 2 : 0);
    let s = this.frames.get(key);
    if (!s) this.frames.set(key, s = this.ofFrame(wide, glow));
    return s;
  }
  private readonly frames = new Map<number, Shape>();

  private ofFrame(wide: boolean, glow: boolean): Shape {
    const { textures } = this.facts.blocks, find = (...names: string[]): number => names.map((n) => textures.findIndex((t) => t.name === n)).find((i) => i >= 0) ?? -1;
    const wood = max(0, find('block/birch_planks', 'blocks/planks_birch')), own = find(glow ? 'block/glow_item_frame' : 'block/item_frame', 'blocks/itemframe_background');
    // the border's width and where it begins; without the leather's picture wood in its colour
    const a = wide ? 0 : 2, b = 16 - a, z = wide ? 15.001 : 15, back = { tex: own >= 0 ? own : wood, ...(own >= 0 ? {} : { tint: 0 }) };
    const bar = (x0: number, y0: number, x1: number, y1: number): BlockElement => ({
      from: [x0, y0, z], to: [x1, y1, 16], faces: {
        down: { uv: [x0, 0, x1, 1], tex: wood }, up: { uv: [x0, 15, x1, 16], tex: wood }, north: { uv: [16 - x1, 16 - y1, 16 - x0, 16 - y0], tex: wood }, south: { uv: [x0, 16 - y1, x1, 16 - y0], tex: wood },
        west: { uv: [15, 16 - y1, 16, 16 - y0], tex: wood }, east: { uv: [0, 16 - y1, 1, 16 - y0], tex: wood },
      },
    });
    const c = a + 1, d = b - 1, inner: BlockElement = { from: [c, c, wide ? 15.001 : 15.5], to: [d, d, 16], faces: { north: { uv: [c, c, d, d], ...back }, south: { uv: [c, c, d, d], ...back } } };
    return this.build(this.bake({ elements: [inner, bar(a, a, b, c), bar(a, d, b, b), bar(a, c, c, d), bar(d, c, b, d)] }), BLOCK_SHEET, this.numbers);
  }

  private bake(m: Pick<BlockModel, 'elements'> | undefined): Face[] { return m ? bakeModel({ elements: m.elements as BlockElement[] }, { model: 0 }).map((q) => faceOf(q)) : []; }

  private build(faces: Face[], sheet: number, numbers: ArrayLike<number>): Shape {
    if (!faces.length) return NOTHING;
    const groups = new Map<string, Face[]>(), low: V3 = [Infinity, Infinity, Infinity], high: V3 = [-Infinity, -Infinity, -Infinity];
    for (const f of faces) {
      const key = `${f.tint} ${f.blend} ${f.glow}`, g = groups.get(key);
      if (g) g.push(f); else groups.set(key, [f]);
      for (const p of f.pos) for (let a = 0; a < 3; a++) { low[a] = Math.min(low[a], p[a]); high[a] = Math.max(high[a], p[a]); }
    }
    const pieces = [...groups.values()].map((g): Piece => {
      const w = new VertexWriter();
      for (const f of g) for (const i of [0, 1, 2, 0, 2, 3]) w.vertex(...f.pos[i], ...f.uv[i], ...f.normal, 0, numbers[f.tex]);
      return { mesh: this.batch.mesh(w), sheet, blend: g[0].blend, tint: g[0].tint, glow: g[0].glow };
    });
    // solid pieces first
    return { pieces: pieces.sort((a, b) => Number(a.blend) - Number(b.blend)), low, high };
  }
}
