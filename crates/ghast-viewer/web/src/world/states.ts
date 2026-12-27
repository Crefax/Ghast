/**
 * What the world worker knows of a block state, as flat tables.
 *
 * A state of the server is a number of up to 32 bits (`native`). The worker gives each one it meets a dense
 * 16-bit number of its own, the page state, and everything else (store, light, mesher) works with that. In the
 * legacy family one native state may have several page states: the neighbours choose the look (see legacy18.ts).
 * Facts are filled when a page state is assigned, its quads when the mesher first needs them.
 */
import { StateFlag, STATES_LAYOUT, type BlockInfo, type BlocksFile, type Family, type ModelRef, type StateTable, type TintRule } from '../shared/data.js';
import { bakeModel, Q, Quads, type BakedQuad, type LayerRule } from './bake.js';
import { hashPosition, hashPositionLow, seed, shiftSeed } from './rng.js';

export const MAX_STATES = 65536;
/** Page state 0 is air, 1 is what lies below the world and in columns that are not there: hides faces, casts no shade. */
export const AIR = 0, VOID = 1;

/** Bits of {@link States.kind}: what the mesher has to do for a state. */
export const Kind = { Model: 1, Fluid: 2, Entity: 4, Neighbours: 8 } as const;

/**
 * Bits of {@link States.word}. The mesher ors the light of the cell into the low twelve bits, so that four words
 * can be added: block light 0..5, sky light 6..11, dark cells 12..14.
 */
export const Word = {
  light: 0xfff, sum: 0x7fff,
  dark: 1 << 12, permeable: 1 << 15,
  /** 16..21: the state covers the whole side in this direction. */
  cover: 16,
  /** The light of the cell is not just what is stored: light of its own, or that of its neighbours. */
  special: 1 << 22,
  opaque: 1 << 23,
  /** Covers a part of some side. */
  covers: 1 << 24,
} as const;

/**
 * {@link States.hide}: bit d is set when a neighbour can cover the face on side d; with `ask` there is more to it (a
 * group, a face that is never drawn) and only {@link States.hides} knows.
 */
export const Hide = { ask: 64 } as const;
/** The side shape of a face that is never drawn. */
const NEVER = 2;

/** Tint codes at and above {@link Tint.grass} are biome colours, others the colour itself, -1 none. */
export const Tint = { none: -1, grass: 0x1000000, foliage: 0x1000001, dryFoliage: 0x1000002, water: 0x1000003, grassBelow: 0x1000004 } as const;

/** What differs between the versions in how blocks are drawn and lit. */
export interface Rules {
  family: Family;
  /** The random choice of a variant (see `Visual` in shared/data.ts). */
  random: 'hash' | 'long' | 'int';
  /** Position offsets of blocks with smooth light go by the real height (1.8.9). */
  offsetByHeight: boolean;
  /** Which cells without light take the light of the cell in front of the face when a corner is averaged. */
  fill: 'dark' | 'each' | 'sky';
  /** Below this level of both lights in front of the face nothing is filled. */
  fillAbove: number;
  /** A corner cell hidden behind two others is replaced by the same side cell for all four corners (from 1.16.5 on). */
  oneSide: boolean;
  /** Partial faces that look up or down are weighted too (from 1.12.2 on). */
  weighLevel: boolean;
  fluid: 'legacy' | 'classic' | 'modern';
  /** The side of a fluid takes the light in front of it (before 26.x) or its own. */
  fluidSideOutside: boolean;
  /** The underside of water has the biome's colour (from 1.16.5 on). */
  fluidBottomTint: boolean;
  /** Blocks that get the overlay texture on water behind them. */
  overlay: 'none' | 'glass' | 'transparent';
  /**
   * Slabs before 1.13: where there is no light at all, that of the cell below is taken. In 1.8.9 at the cells that are
   * slabs, whatever is drawn; in 1.12.2 at every cell a slab's own faces look at.
   */
  slabs: 'none' | 'cells' | 'faces';
}

/** `id`: the asset version (`AssetManifest.id`). */
export function rulesOf(id: string, family: Family): Rules {
  const legacy = family === 'legacy', modern = family === 'modern', v18 = id.startsWith('1.8');
  return {
    family,
    random: legacy ? 'hash' : modern ? 'int' : 'long',
    offsetByHeight: v18,
    fill: !modern ? 'dark' : id.startsWith('26.1') ? 'each' : 'sky',
    fillAbove: modern ? 2 : -1,
    oneSide: !legacy,
    weighLevel: !v18,
    fluid: family,
    fluidSideOutside: !modern,
    fluidBottomTint: !legacy,
    overlay: v18 ? 'none' : legacy ? 'glass' : 'transparent',
    slabs: v18 ? 'cells' : legacy ? 'faces' : 'none',
  };
}

/** A weighted choice for each part of a visual; quads as ranges of {@link States.quads}. */
export interface Choice { multipart: boolean; parts: Array<{ total: number; weights: number[]; first: number[]; count: number[] }> }

export class States {
  readonly rules: Rules;
  readonly quads = new Quads();
  readonly choices: Choice[] = [];
  /** Page states given so far. */
  count = 0;

  readonly native = new Uint32Array(MAX_STATES);
  /** Index into `BlocksFile.blocks`. */
  readonly block = new Uint16Array(MAX_STATES);
  readonly visual = new Uint16Array(MAX_STATES);
  /** {@link StateFlag} bits. */
  readonly flags = new Uint16Array(MAX_STATES);
  readonly word = new Uint32Array(MAX_STATES);
  readonly kind = new Uint8Array(MAX_STATES);

  readonly emission = new Uint8Array(MAX_STATES);
  /** Light lost on the way in, 1..15; sky light: 0 when full light goes straight down without loss. */
  readonly dimBlock = new Uint8Array(MAX_STATES);
  readonly dimSky = new Uint8Array(MAX_STATES);

  /** Where the state's six entries in {@link sideSets} (twice) and {@link groupSets} begin. */
  readonly own = new Uint32Array(MAX_STATES);
  readonly cover = new Uint32Array(MAX_STATES);
  readonly groups = new Uint32Array(MAX_STATES);
  /** What can hide the state's faces: see {@link Hide}. */
  readonly hide = new Uint8Array(MAX_STATES);
  readonly fluid = new Uint8Array(MAX_STATES);
  /** Indices into `BlocksFile.shapes`: what the crosshair and the camera behind the bot meet. */
  readonly outline = new Uint16Array(MAX_STATES);
  readonly camera = new Uint16Array(MAX_STATES);

  /** Quads that are always drawn: a range of {@link quads}; -1 before {@link resolve}. */
  readonly first = new Int32Array(MAX_STATES).fill(-1);
  readonly quadCount = new Int32Array(MAX_STATES);
  /** The visual has a random choice: index into {@link choices} + 1, and then `first` is not used. */
  readonly choice = new Int32Array(MAX_STATES);
  /** Sides on which quads may be hidden, and whether some quads never are (bit 6). */
  readonly culled = new Uint8Array(MAX_STATES);
  /** By tint index; null without tints. */
  readonly tints: Array<Int32Array | null> = [];
  /** Index into {@link offsets} + 1, 0 for none. */
  readonly offset = new Uint8Array(MAX_STATES);
  readonly offsets: Array<[h: number, v: number]> = [];

  /** `BlocksFile.sideSets` and `groupSets` back to back, six per set. */
  readonly sideSets: Uint16Array;
  readonly groupSets: Uint16Array;
  /** Sets added here: every side whole, and the group of fast leaves. */
  private readonly wholeSides: number;
  private readonly leafGroup: number;
  private readonly sideCount: number;
  /** Side shapes with every bit set. */
  private readonly whole: Uint8Array;
  /** 0 unknown, 1 no, 2 yes. */
  private readonly within: Uint8Array;
  private readonly filled: Uint8Array;

  /** By native state: its neighbours choose the look (set by legacy18.ts). */
  neighbours: Uint8Array | null = null;

  private readonly pageOf: Int32Array;
  private readonly blockOf: Uint16Array;
  private unknown = -1;
  private readonly leaves: Uint8Array;
  private readonly slabs: Uint8Array;
  private readonly bodiless: Uint8Array;
  private readonly baked = new Map<number, [first: number, count: number]>();
  private readonly layerOf: ArrayLike<number> | null;
  private fancy = true;

  /** `layerOf`: GPU layer of each texture; without it a texture's own index is used. */
  constructor(readonly data: BlocksFile, readonly table: StateTable, id: string, family: Family, layerOf?: ArrayLike<number>) {
    this.rules = rulesOf(id, family);
    this.layerOf = layerOf ?? null;
    this.wholeSides = data.sideSets.length * 6;
    this.sideSets = Uint16Array.from([...data.sideSets.flat(), 1, 1, 1, 1, 1, 1]);
    this.leafGroup = data.groupSets.length * 6;
    this.groupSets = Uint16Array.from([...data.groupSets.flat(), ...new Array(6).fill(0xffff)]);
    this.sideCount = data.sides.length;
    this.whole = Uint8Array.from(data.sides, (rows, i) => (i === 1 || (i > NEVER && rows.every(r => (r & 0xffff) === 0xffff)) ? 1 : 0));
    this.within = new Uint8Array(this.sideCount * this.sideCount);
    this.filled = new Uint8Array(this.sideCount * this.sideCount);
    this.pageOf = new Int32Array(table.count).fill(-1);
    this.blockOf = new Uint16Array(table.count);
    data.blocks.forEach((b, i) => this.blockOf.fill(i, b.first, b.first + b.count));
    this.leaves = Uint8Array.from(data.blocks, b => (/(^|_)leaves2?$/.test(b.name) ? 1 : 0));
    this.slabs = Uint8Array.from(data.blocks, b => (this.rules.slabs !== 'none' && /(^|_)slab2?$/.test(b.name) ? 1 : 0));
    this.bodiless = Uint8Array.from(data.blocks, b => (/^((cob)?web|bamboo_sapling)$|(^|_)(sign|banner|pressure_plate)$/.test(b.name) ? 1 : 0));
    // air, then the outside
    this.count = 2;
    this.flags[AIR] = StateFlag.Air | StateFlag.Permeable;
    this.word[AIR] = Word.permeable;
    this.dimBlock[AIR] = 1;
    this.flags[VOID] = StateFlag.Opaque | StateFlag.FullCollision | StateFlag.StopsRain | StateFlag.Solid;
    this.word[VOID] = Word.permeable | Word.opaque | 63 << Word.cover;
    this.dimBlock[VOID] = this.dimSky[VOID] = 15;
    this.own[VOID] = this.cover[VOID] = this.wholeSides;
    this.tints[AIR] = this.tints[VOID] = null;
    if (table.count) this.pageOf[0] = AIR;
  }

  /** The page state of a server state, as it looks without neighbours. */
  id(native: number): number {
    if (native >= this.table.count) return this.unknown < 0 ? (this.unknown = this.unknownState(native)) : this.unknown;
    const p = this.pageOf[native];
    return p >= 0 ? p : (this.pageOf[native] = this.assign(native, this.table.visual[native]));
  }

  /** Another look of a state: the same facts, another visual. The caller remembers the answer. */
  withVisual(state: number, visual: number): number {
    if (visual === this.visual[state]) return state;
    return this.assign(this.native[state], visual, true);
  }

  info(state: number): BlockInfo | undefined { return state > VOID ? this.data.blocks[this.block[state]] : undefined; }

  /** The value of a block state property (not in the legacy family). */
  property(native: number, name: string): string | undefined {
    const b = this.data.blocks[this.blockOf[native]];
    let i = native - b.first;
    for (let k = (b.props?.length ?? 0) - 1; k >= 0; k--) {
      const [n, values] = this.data.properties[b.props![k]];
      if (n === name) return values[i % values.length];
      i = Math.floor(i / values.length);
    }
    return undefined;
  }

  private assign(native: number, visual: number, chosen = false): number {
    // 65 536 looks: more than any version has; one too many shows as the first one
    if (this.count === MAX_STATES) return VOID + 1;
    const s = this.count++, t = this.table, blockIndex = this.blockOf[native], b = this.data.blocks[blockIndex];
    const flags = t.flags[native];
    this.native[s] = native;
    this.block[s] = blockIndex;
    this.visual[s] = visual;
    this.flags[s] = flags;
    this.emission[s] = t.light[native] >> 4;
    const dim = t.light[native] & 15;
    // before 1.13 light enters a block that glows even when it is solid
    this.dimBlock[s] = this.rules.family === 'legacy' && dim === 15 && this.emission[s] ? 1 : Math.max(1, dim);
    this.dimSky[s] = dim;
    this.own[s] = t.own[native] * 6;
    this.cover[s] = t.cover[native] * 6;
    this.fluid[s] = t.fluid[native];
    this.outline[s] = t.outline[native];
    this.camera[s] = (t.camera ?? t.outline)[native];
    this.word[s] = this.wordOf(s);
    this.setGroups(s);
    if (flags & StateFlag.Air) { this.tints[s] = null; return s; }
    this.kind[s] = (!chosen && this.neighbours?.[native] ? Kind.Neighbours : 0) | (visual ? Kind.Model : 0) | (this.fluid[s] ? Kind.Fluid : 0) | (b.entity ? Kind.Entity : 0);
    this.tints[s] = b.tint?.length ? Int32Array.from(b.tint, r => this.tintCode(r, native)) : null;
    if (b.offset) {
      let i = this.offsets.findIndex(o => o[0] === b.offset![0] && o[1] === b.offset![1]);
      if (i < 0) i = this.offsets.push(b.offset) - 1;
      this.offset[s] = i + 1;
    }
    return s;
  }

  private wordOf(s: number): number {
    const f = this.flags[s];
    let cover = 0;
    for (let d = 0; d < 6; d++) {
      const side = this.sideSets[this.cover[s] + d];
      cover |= this.whole[side] ? 1 << Word.cover + d : side ? Word.covers : 0;
    }
    return ((f & StateFlag.Dark ? Word.dark : 0) | (f & StateFlag.Permeable ? Word.permeable : 0) | (f & StateFlag.Opaque ? Word.opaque : 0)
      | (this.emission[s] || f & (StateFlag.Emissive | StateFlag.NeighbourLight) ? Word.special : 0) | cover) >>> 0;
  }

  private setGroups(s: number): void {
    this.groups[s] = !this.fancy && this.leaves[this.block[s]] ? this.leafGroup : this.table.groups[this.native[s]] * 6;
    let hide = 0;
    for (let d = 0; d < 6; d++) {
      const side = this.sideSets[this.own[s] + d];
      if (this.groupSets[this.groups[s] + d] || side === NEVER) hide |= Hide.ask;
      if (side) hide |= 1 << d;
    }
    this.hide[s] = hide;
  }

  /** A state the data does not know (another registry): the missing model, solid. */
  private unknownState(native: number): number {
    const s = this.count++;
    this.native[s] = native;
    this.visual[s] = 1;
    this.flags[s] = StateFlag.Opaque | StateFlag.Dark | StateFlag.FullCollision | StateFlag.StopsRain | StateFlag.Solid;
    this.dimBlock[s] = this.dimSky[s] = 15;
    this.own[s] = this.cover[s] = this.wholeSides;
    this.outline[s] = this.camera[s] = 1;
    this.word[s] = this.wordOf(s);
    this.kind[s] = Kind.Model;
    this.tints[s] = null;
    return s;
  }

  private tintCode(rule: TintRule, native: number): number {
    const legacy = this.rules.family === 'legacy';
    const value = (name: string, mask: number): number => (legacy ? native & mask : Number(this.property(native, name) ?? 0));
    switch (rule) {
      case null: return Tint.none;
      case 'grass': case 'grass_block': return Tint.grass;
      case 'double_plant': return (legacy ? (native & 8) !== 0 : this.property(native, 'half') === 'upper') ? Tint.grassBelow : Tint.grass;
      case 'foliage': return Tint.foliage;
      case 'dry_foliage': return Tint.dryFoliage;
      case 'water': return Tint.water;
      case 'stem': { const age = value('age', 7); return age * 32 << 16 | 255 - age * 8 << 8 | age * 4; }
      case 'redstone': {
        const f = value('power', 15) / 15;
        const byte = (v: number): number => Math.floor(Math.max(0, Math.min(1, v)) * 255);
        return byte(f * 0.6 + (f > 0 ? 0.4 : 0.3)) << 16 | byte(f * f * 0.7 - 0.5) << 8 | byte(f * f * 0.6 - 0.7);
      }
      default: return rule;
    }
  }

  private readonly shift: [number, number, number] = [0, 0, 0];
  /**
   * How far a block with a position offset stands off its place, in blocks (one array, filled anew every time).
   * `y` is 0 but for blocks with smooth light in 1.8.9 ({@link Rules.offsetByHeight}).
   */
  offsetAt(state: number, x: number, y: number, z: number): readonly [number, number, number] {
    const { shift } = this, i = this.offset[state];
    if (!i) { shift[0] = shift[1] = shift[2] = 0; return shift; }
    let s: number;
    if (this.rules.random === 'hash') s = hashPositionLow(x, y, z) >> 16;
    else { hashPosition(x, y, z); shiftSeed(); s = seed.lo; }
    const [h, v] = this.offsets[i - 1];
    shift[0] = Math.max(-h, Math.min(h, ((s & 15) / 15 - 0.5) * 0.5));
    shift[1] = ((s >> 4 & 15) / 15 - 1) * v;
    shift[2] = Math.max(-h, Math.min(h, ((s >> 8 & 15) / 15 - 0.5) * 0.5));
    return shift;
  }

  // ---- quads -------------------------------------------------------------------------------------------

  /** Bakes the state's quads. */
  resolve(state: number): void {
    const v = this.data.visuals[this.visual[state]] ?? [], b = this.info(state);
    const fast = !this.fancy && b && this.leaves[this.block[state]];
    const layer: LayerRule = fast ? 0 : b?.layer;
    if (v.every(p => typeof p === 'number')) {
      // the parts of one state share the first part's say on smooth light
      const quads = v.map(p => this.quadsOf(p as number));
      const smooth = quads.find(q => q.length)?.[0].smooth ?? true;
      if (v.length === 1) [this.first[state], this.quadCount[state]] = this.range(v[0] as number, layer);
      else {
        this.first[state] = this.quads.count;
        for (const list of quads) for (const q of list) this.add({ ...q, smooth }, layer);
        this.quadCount[state] = this.quads.count - this.first[state];
      }
      this.choice[state] = 0;
      this.culled[state] = cullMask(quads.flat());
      return;
    }
    const all: BakedQuad[] = [];
    const parts = v.map((p) => {
      const list: Array<[number, number]> = typeof p === 'number' ? [[p, 1]] : p;
      for (const [r] of list) all.push(...this.quadsOf(r));
      const ranges = list.map(([r]) => this.range(r, layer));
      return { total: list.reduce((n, [, w]) => n + w, 0), weights: list.map(([, w]) => w), first: ranges.map(r => r[0]), count: ranges.map(r => r[1]) };
    });
    this.choices.push({ multipart: !!b?.multipart, parts });
    this.choice[state] = this.choices.length;
    this.first[state] = 0;
    this.culled[state] = cullMask(all);
  }

  /** A ref's quads in the table, baked on first use. */
  private range(ref: number, layer: LayerRule): [number, number] {
    const key = ref * 5 + (layer ?? 4);
    let r = this.baked.get(key);
    if (!r) {
      const first = this.quads.count;
      for (const q of this.quadsOf(ref)) this.add(q, layer);
      r = [first, this.quads.count - first];
      this.baked.set(key, r);
    }
    return r;
  }

  private quadsOf(ref: number): BakedQuad[] {
    const r: ModelRef | undefined = this.data.refs[ref], m = r && this.data.models[r.model];
    return m ? bakeModel(m, r) : [];
  }

  private add(q: BakedQuad, layer: LayerRule): void {
    const l = layer ?? q.layer;
    this.quads.add(q, l === 3 ? 1 : l, l === 3, this.layer(q.texture));
  }

  /** GPU layer of a texture. */
  layer(texture: number): number { return this.layerOf ? this.layerOf[texture] : texture; }

  /** Fancy leaves are cut out; fast ones are solid and hide the leaves behind them. Drops every baked quad. */
  setLeaves(fancy: boolean): void {
    if (fancy === this.fancy) return;
    this.fancy = fancy;
    this.quads.clear();
    this.baked.clear();
    this.choices.length = 0;
    this.first.fill(-1);
    this.choice.fill(0);
    for (let s = 2; s < this.count; s++) if (s !== this.unknown) this.setGroups(s);
  }

  /** Slabs, double ones too, by block: for {@link Rules.slabs}, so only before 1.13. */
  isSlab(state: number): boolean { return state > VOID && this.slabs[this.block[state]] === 1; }

  /** Particles cannot be in it: not plants, not fluids, not what is solid only by name; a chorus flower is a full block and not solid. */
  stopsBodies(state: number): boolean {
    const f = this.flags[state];
    return !(f & StateFlag.Air) && (f & (StateFlag.Solid | StateFlag.FullCollision)) !== 0 && !(state > VOID && this.bodiless[this.block[state]]);
  }

  // ---- side shapes ------------------------------------------------------------------------------------

  /** Whether a model face of `state` on side `d` is hidden by the state in front of it. */
  hides(state: number, front: number, d: number): boolean {
    const g = this.groupSets[this.groups[state] + d];
    if (g && g === this.groupSets[this.groups[front] + (d ^ 1)]) return true;
    const own = this.sideSets[this.own[state] + d], cover = this.sideSets[this.cover[front] + (d ^ 1)];
    return own === NEVER || cover === 1 || (own !== 0 && cover !== 0 && this.isWithin(own, cover));
  }

  /** Every bit of side shape `a` is set in `b`. */
  private isWithin(a: number, b: number): boolean {
    const k = a * this.sideCount + b;
    if (!this.within[k]) {
      const ra = this.data.sides[a], rb = this.data.sides[b];
      this.within[k] = ra.every((r, i) => (r & ~rb[i]) === 0) ? 2 : 1;
    }
    return this.within[k] === 2;
  }

  /** Light between two cells is stopped by their shapes: together they fill the side between them. */
  stopsLight(from: number, to: number, d: number): boolean {
    const a = this.flags[from] & StateFlag.ShapeLight ? this.sideSets[this.cover[from] + d] : 0;
    const b = this.flags[to] & StateFlag.ShapeLight ? this.sideSets[this.cover[to] + (d ^ 1)] : 0;
    if (this.whole[a] || this.whole[b]) return true;
    if (!a && !b) return false;
    const k = a * this.sideCount + b;
    if (!this.filled[k]) {
      const ra = this.data.sides[a], rb = this.data.sides[b];
      this.filled[k] = ra.every((r, i) => ((r | rb[i]) & 0xffff) === 0xffff) ? 2 : 1;
    }
    return this.filled[k] === 2;
  }

  /** The state covers a side from the bottom up to `height` (0..1), as wide as the block. */
  coversUpTo(state: number, d: number, height: number): boolean {
    const c = this.sideSets[this.cover[state] + d];
    if (!c || this.whole[c]) return c !== 0;
    const rows = this.data.sides[c];
    for (let y = 0; y < 16 && y / 16 < height; y++) if ((rows[y] & 0xffff) !== 0xffff) return false;
    return true;
  }
}

function cullMask(quads: BakedQuad[]): number {
  let m = 0;
  for (const q of quads) m |= 1 << (q.cull === Q.noCull ? 6 : q.cull);
  return m;
}

/** The binary state table as arrays over the file. */
export function readStateTable(file: ArrayBuffer): StateTable {
  const [magic, format, count] = new Uint32Array(file, 0, 3);
  if (magic !== STATES_LAYOUT.magic || format !== STATES_LAYOUT.format) throw new Error('not a state table this page knows');
  let at: number = STATES_LAYOUT.header;
  const table: Record<string, unknown> = { count };
  for (const name of STATES_LAYOUT.u16) { table[name] = new Uint16Array(file, at, count); at += count * 2; }
  for (const name of STATES_LAYOUT.u8) { table[name] = new Uint8Array(file, at, count); at += count; }
  // (not in older files)
  for (const name of STATES_LAYOUT.u16More) if (at + count * 2 <= file.byteLength) { table[name] = new Uint16Array(file, at, count); at += count * 2; }
  return table as unknown as StateTable;
}
