/** The oracle's dumps of the real clients (oracle/README.md, "Render facts" and "Block keys") as the worker's data. */
import fs from 'node:fs';
import path from 'node:path';
import zlib from 'node:zlib';
import { StateFlag as F, type BlockInfo, type BlocksFile, type StateTable } from '../../src/shared/data.js';

/** From the web folder, where npm runs everything. */
const ROOT = path.resolve('../../../tests/golden');

export function lines(version: string, name: string): any[] | null {
  const file = path.join(ROOT, version, `${name}.jsonl.gz`);
  if (!fs.existsSync(file)) return null;
  return zlib.gunzipSync(fs.readFileSync(file)).toString().trim().split('\n').map(l => JSON.parse(l));
}

/** Blocks and state table from `render_facts`; visuals, models and textures are left empty. */
export function factsOf(dump: any[]): { data: BlocksFile; table: StateTable } {
  const NONE = [0, 0, 0, 0, 0, 0], sideSets: number[][] = [NONE], groupSets: number[][] = [NONE];
  const set = (sets: number[][], v: number[]): number => { const i = sets.findIndex(s => String(s) === String(v)); return i < 0 ? sets.push(v) - 1 : i; };
  const full = new Array(16).fill(0xffff), sides = [new Array(16).fill(0), full, full];
  const facts: any[] = [], blocks: BlockInfo[] = [];
  let count = 0;
  for (const l of dump) {
    if (l.type === 'side') sides[l.id] = Array.from({ length: 16 }, (_, r) => parseInt(l.rows.slice(r * 4, r * 4 + 4), 16));
    if (l.type === 'facts') facts[l.id] = l;
    if (l.type === 'block') { blocks.push({ name: l.name, first: l.first, count: l.facts.length }); count = Math.max(count, l.first + l.facts.length); }
  }
  const u16 = (): Uint16Array => new Uint16Array(count);
  const table: StateTable = { count, visual: u16(), own: u16(), cover: u16(), groups: u16(), outline: u16(), flags: u16(), light: new Uint8Array(count), fluid: new Uint8Array(count) };
  const flag: Record<string, number> = { solid: F.Opaque, full_collision: F.FullCollision, permeable: F.Permeable, emissive: F.Emissive, shape_light: F.ShapeLight, neighbour_light: F.NeighbourLight };
  for (const l of dump) if (l.type === 'block') l.facts.forEach((n: number, i: number) => {
    if (n < 0) return;
    const s = l.first + i, f = facts[n];
    table.own[s] = set(sideSets, f.own); table.cover[s] = set(sideSets, f.cover); table.groups[s] = set(groupSets, f.groups ?? NONE);
    table.flags[s] = f.flags.reduce((b: number, k: string) => b | (flag[k] ?? 0), f.shade[0] < 1 ? F.Dark : 0) | (/^(air|cave_air|void_air)$/.test(l.name) ? F.Air : 0);
    table.light[s] = f.emission << 4 | f.dampening;
  });
  return {
    table,
    data: {
      textures: [], models: [], refs: [], visuals: [], blocks, properties: [], sides, sideSets, groupSets, shapes: [[], [0, 0, 0, 16, 16, 16]],
      fluids: { water: { still: 0, flow: 0 }, lava: { still: 0, flow: 0 } }, destroy: [],
    },
  };
}
