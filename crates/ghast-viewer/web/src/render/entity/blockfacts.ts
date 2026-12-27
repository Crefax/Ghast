/** What the page itself asks about the server's block states: names, properties, the look without neighbours. */
import type { BlockInfo, BlocksFile, StateTable, TintRule } from '../../shared/data.js';
import { readStateTable } from '../../world/states.js';
import type { DataSet } from '../../world/dataset.js';

/** Sides as numbers: 0 down, 1 up, 2 north, 3 south, 4 west, 5 east. */
export const SIDE: Record<string, number> = { down: 0, up: 1, north: 2, south: 3, west: 4, east: 5 };
/** Degrees about y by such a number, as the game counts them: 0 south, 90 west, 180 north, 270 east. */
export const YAW_OF = [0, 0, 180, 0, 90, 270] as const;

/** Colours of tinted blocks where no biome says another: in a hand, on a minecart. */
const DEFAULTS: Partial<Record<Exclude<TintRule, number | null>, number>> = { grass: 0x7cbd6b, grass_block: 0x7cbd6b, double_plant: 0x7cbd6b, foliage: 0x48b518, dry_foliage: 0x5c3c32 };

export class BlockFacts {
  readonly blocks: BlocksFile;
  readonly table: StateTable;
  /** `id << 4 | metadata`: no names of properties. */
  readonly legacy: boolean;

  constructor({ blocks, states, family }: Pick<DataSet, 'blocks' | 'states' | 'family'>) {
    this.blocks = blocks; this.table = readStateTable(states); this.legacy = family === 'legacy';
  }

  info(state: number): BlockInfo | undefined {
    const { blocks } = this.blocks;
    let lo = 0, hi = blocks.length - 1;
    while (lo < hi) { const mid = (lo + hi + 1) >> 1; if (blocks[mid].first <= state) lo = mid; else hi = mid - 1; }
    const b = blocks[lo];
    return b && state >= b.first && state < b.first + b.count ? b : undefined;
  }
  name(state: number): string { return this.info(state)?.name ?? ''; }

  /** The value of a property (not in the legacy family). */
  property(state: number, name: string): string | undefined {
    const b = this.info(state);
    if (!b?.props) return undefined;
    let i = state - b.first;
    for (let k = b.props.length - 1; k >= 0; k--) {
      const [n, values] = this.blocks.properties[b.props[k]];
      if (n === name) return values[i % values.length];
      i = Math.floor(i / values.length);
    }
    return undefined;
  }

  /** The state with this name whose properties are these, the block's first one for the rest. */
  state(name: string, props: Record<string, string> = {}): number | undefined {
    const b = this.blocks.blocks.find((x) => x.name === name);
    if (!b) return undefined;
    let i = 0;
    for (const p of b.props ?? []) {
      const [n, values] = this.blocks.properties[p];
      i = i * values.length + Math.max(0, values.indexOf(props[n]));
    }
    return b.first + i;
  }

  /** The side a block looks to, by number; `horizontal`: 1.8's four in the metadata of chests, wall signs, heads. */
  facing(state: number, or = 2): number {
    if (!this.legacy) return SIDE[this.property(state, 'facing') ?? ''] ?? or;
    const m = state & 7;
    return m >= 2 && m <= 5 ? m : or;
  }

  water(state: number): boolean { return this.table.fluid[state] >> 5 === 1; }

  /** The colour of a tint index without a world. */
  tint(state: number, index: number): number {
    const rule = this.info(state)?.tint?.[index];
    if (typeof rule === 'number') return rule;
    if (rule === 'redstone') {
      const p = Number(this.property(state, 'power') ?? 0) / 15, c = (v: number): number => Math.round(Math.max(0, v) * 255);
      return c(p ? p * 0.6 + 0.4 : 0.3) << 16 | c(p * p * 0.7 - 0.5) << 8 | c(p * p * 0.6 - 0.7);
    }
    if (rule === 'stem') { const age = Number(this.property(state, 'age') ?? 0); return age * 32 << 16 | 255 - age * 8 << 8 | age * 4; }
    return rule ? DEFAULTS[rule] ?? 0xffffff : 0xffffff;
  }
}
