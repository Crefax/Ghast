/**
 * What the extras want to know of a block state of the session's version: its name and properties in words, its colour on
 * a map, whether mobs spawn on it. Out of the same files the world is drawn with. No GL.
 */
import type { BlockInfo, StateTable, TintRule } from '../shared/data.js';
import type { WorldInfo } from '../shared/protocol2.js';
import type { DataSet } from '../world/dataset.js';
import { readStateTable } from '../world/states.js';
import { BiomeColors, biomesById } from '../world/tint.js';

const UP = 1;
/** `BiomeColors.at` counts the kinds of colours like this. */
const KINDS: Record<string, number> = { grass: 0, grass_block: 0, double_plant: 0, foliage: 1, dry_foliage: 2, water: 3 };
/** Blocks nothing spawns on although they are solid, and those nothing spawns in although they are open. */
const NEVER_ON = /^(bedrock|barrier|magma_block|magma)$/, NEVER_IN = /(^|_)(rail|button|lever|pressure_plate|tripwire|wire|torch|fire|cactus|sweet_berry_bush|wither_rose|cobweb|web|portal)$/;

/** Bytes of a mip chain down to one pixel. */
const chain = (size: number): number => { let n = 0; for (let s = size; s; s >>= 1) n += s * s * 4; return n; };

export class BlockBook {
  private readonly pack: Uint8Array;
  private readonly infos = new Map<number, BlockInfo | null>();
  /** By state: 0xRRGGBB before the tint, and the rule of it. */
  private readonly colors = new Map<number, { color: number; tint: TintRule | undefined } | null>();
  private biomes: { of: WorldInfo['biomes'] | undefined; colors: BiomeColors } | null = null;

  constructor(private readonly set: Omit<DataSet, 'id' | 'states'> & { states?: ArrayBuffer }, private readonly table: StateTable = readStateTable(set.states!)) {
    this.pack = new Uint8Array(set.pack);
  }

  info(state: number): BlockInfo | null {
    let b = this.infos.get(state);
    if (b === undefined) this.infos.set(state, b = this.set.blocks.blocks.find(o => state >= o.first && state < o.first + o.count) ?? null);
    return b;
  }
  name(state: number): string { return this.info(state)?.name ?? ''; }

  /** The properties of a state as `name=value`; before 1.13 its number. */
  properties(state: number): string[] {
    const b = this.info(state), out: string[] = [];
    if (this.set.family === 'legacy') return state & 15 ? [`data ${state & 15}`] : [];
    if (!b?.props) return out;
    let i = state - b.first;
    for (let k = b.props.length - 1; k >= 0; k--) {
      const [name, values] = this.set.blocks.properties[b.props[k]];
      out.unshift(`${name}=${values[i % values.length]}`);
      i = Math.floor(i / values.length);
    }
    return out;
  }

  /** Whether a monster may stand on `below` with `inside` where its feet are, as far as the blocks go. */
  spawnable(below: number, inside: number): boolean {
    const { table, set: { blocks } } = this;
    if (below >= table.count || inside >= table.count || table.fluid[inside] || table.light[below] >> 4 >= 14) return false;
    // (a side that hides the one above it all: solid ones, but not glass or leaves)
    return (blocks.sideSets[table.cover[below]]?.[UP] ?? 0) === 1 && !NEVER_ON.test(this.name(below)) && !NEVER_IN.test(this.name(inside));
  }

  /** A state's colour seen from above, in a biome of `world`, at a place. */
  mapColor(state: number, world: WorldInfo | null, biome: number, x: number, z: number): number {
    let c = this.colors.get(state);
    if (c === undefined) this.colors.set(state, c = this.top(state));
    if (!c) return 0;
    if (typeof c.tint === 'number') return times(c.color, c.tint);
    const kind = typeof c.tint === 'string' ? KINDS[c.tint] : undefined;
    return kind === undefined ? c.color : times(c.color, this.tints(world).at(kind, biome, x, z));
  }

  private tints(world: WorldInfo | null): BiomeColors {
    const { set } = this, of = world?.biomes.length ? world.biomes : undefined;
    if (!this.biomes || this.biomes.of !== of) this.biomes = { of, colors: new BiomeColors(biomesById(set.biomes, of), new Uint8Array(set.colormaps), set.family === 'legacy') };
    return this.biomes.colors;
  }

  /** The texture on top of a state, as one colour. */
  private top(state: number): { color: number; tint: TintRule | undefined } | null {
    const { set: { blocks }, table } = this, b = this.info(state);
    if (!b || state >= table.count) return null;
    if (b.fluid) return { color: this.mean(blocks.fluids[b.fluid].still), tint: b.fluid === 'water' ? 'water' : undefined };
    let best = -Infinity, tex: number | undefined, tint: number | undefined;
    for (const part of blocks.visuals[table.visual[state]] ?? []) {
      const ref = blocks.refs[typeof part === 'number' ? part : part[0][0]], model = blocks.models[ref?.model ?? 0];
      for (const e of model?.elements ?? []) {
        const top = Math.max(e.from[1], e.to[1]), face = e.faces.up;
        if (face && top > best) { best = top; tex = face.tex; tint = face.tint; }
      }
      if (tex === undefined) tex = model?.particle;
    }
    if (tex === undefined) return null;
    return { color: this.mean(tex), tint: tint === undefined ? undefined : b.tint?.[tint] };
  }

  /** The smallest picture of a texture: one pixel. */
  private mean(texture: number): number {
    const t = this.set.blocks.textures[texture] ?? this.set.blocks.textures[0], at = t.at + chain(t.size) - 4, { pack } = this;
    return pack[at] << 16 | pack[at + 1] << 8 | pack[at + 2];
  }
}

/** Two colours multiplied. */
function times(a: number, b: number): number {
  const one = (shift: number): number => Math.round((a >> shift & 255) * (b >> shift & 255) / 255) << shift;
  return one(16) | one(8) | one(0);
}

/** `minecraft:oak_stairs` as words. */
export function blockWords(name: string): string { const s = name.replace(/^minecraft:/, '').replace(/_/g, ' '); return s ? s[0].toUpperCase() + s.slice(1) : 'Unknown'; }

/** The light at which monsters spawn: block light at most, and sky light at most in the day. */
export interface SpawnRule { block: number; sky: number }

/** The version's rule: up to 7 before 1.18, from then on only without any block light, where the dimension does not say it. */
export function spawnRule(version: number, world: WorldInfo | null): SpawnRule {
  const limit = world?.typeData?.monster_spawn_block_light_limit;
  return { block: typeof limit === 'number' ? limit : version >= 18 ? 0 : 7, sky: 7 };
}

export type Spawn = 'always' | 'night' | 'never';
/** `light`: sky << 4 | block. */
export const spawnsAt = (rule: SpawnRule, light: number): Spawn => ((light & 15) > rule.block ? 'never' : light >> 4 > rule.sky ? 'night' : 'always');
