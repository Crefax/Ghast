/**
 * Every block state of real data sets through the mesher. Only when they are given, one folder per version with the
 * files of the manifest (`blocks.json`, `states.bin`):
 *
 *   VIEWER_DATA_SETS=<folder> npx vitest run test/world/datasets
 */
import fs from 'node:fs';
import path from 'node:path';
import { describe, expect, it } from 'vitest';
import type { BlocksFile, Family } from '../../src/shared/data.js';
import { Legacy18 } from '../../src/world/legacy18.js';
import { Light, Touched } from '../../src/world/light.js';
import { Mesher } from '../../src/world/mesher.js';
import { Pad } from '../../src/world/pad.js';
import { Kind, readStateTable, States } from '../../src/world/states.js';
import { Store } from '../../src/world/store.js';
import { BiomeColors, Tints } from '../../src/world/tint.js';
import { readVertex } from '../../src/world/vertex.js';

const root = process.env.VIEWER_DATA_SETS ?? '', versions = root ? fs.readdirSync(root).filter(v => fs.existsSync(path.join(root, v, 'blocks.json'))) : [];

describe.runIf(versions.length)('real data sets', () => {
  it.each(versions)('%s: every state is drawn where it has something to draw', (id) => {
    const data: BlocksFile = JSON.parse(fs.readFileSync(path.join(root, id, 'blocks.json'), 'utf8')), table = readStateTable(new Uint8Array(fs.readFileSync(path.join(root, id, 'states.bin'))).buffer);
    const family: Family = data.legacy ? 'legacy' : id === '1.16.5' ? 'classic' : 'modern';
    const states = new States(data, table, id, family), store = new Store(states), pad = new Pad(states);
    store.configure({ minY: 0, rows: 1, sky: true }, 1);
    const light = new Light(store, new Touched(store)), look = family === 'legacy' ? new Legacy18(states, id === '1.12.2') : null;
    const mesher = new Mesher(states, new Tints(store, new BiomeColors([], new Uint8Array(0))), look), wrong: string[] = [];
    // 512 states at a time, each with air around it
    for (let from = 0; from < table.count; from += 512) {
      const cells = new Uint16Array(4096), palette = [0], place = (i: number): number => (i & 7) * 2 | (i >> 3 & 7) * 2 << 4 | (i >> 6) * 2 << 8;
      for (let i = 0; i < 512 && from + i < table.count; i++) { palette.push(from + i); cells[place(i)] = i + 1; }
      for (let c = 0; c < 9; c++) light.add(store.load({ cx: c % 3 - 1, cz: Math.floor(c / 3) - 1, sections: [c === 4 ? { palette, cells } : null], biomes: { kind: 'cells', sections: [] } }));
      pad.fill(store, store.column(0, 0));
      const seen = new Set<number>();
      for (const words of mesher.mesh(pad).passes) for (let q = 0; q < words.length / 16; q++) {
        const v = [0, 1, 2, 3].map(k => readVertex(words, q * 4 + k)), mid = (a: 'x' | 'y' | 'z'): number => (Math.min(...v.map(p => p[a])) + Math.max(...v.map(p => p[a]))) / 2;
        // the block whose place is nearest: models reach a block beyond theirs at most
        const at = [mid('x'), mid('z'), mid('y')].map(m => Math.max(0, Math.min(7, Math.round((m - 0.5) / 2)))), i = at[0] | at[1] << 3 | at[2] << 6;
        seen.add(i);
        if (v.some(p => p.texture >= data.textures.length || p.x < -1 || p.x > 17 || p.y < -1 || p.y > 17 || p.z < -1 || p.z > 17)) wrong.push(`${from + i}: a corner far out or a texture that is not there`);
      }
      for (let i = 0; i < 512 && from + i < table.count; i++) {
        const s = states.id(from + i), visual = data.visuals[states.visual[s]] ?? [];
        const draws = (states.kind[s] & Kind.Fluid) !== 0 || visual.some(p => (typeof p === 'number' ? [p] : p.map(a => a[0])).some(r => data.models[data.refs[r].model].elements.some(e => Object.keys(e.faces).length)));
        if (draws !== seen.has(i)) wrong.push(`${from + i} ${states.info(s)?.name}: ${draws ? 'nothing to see' : 'drawn from nothing'}`);
      }
    }
    expect(wrong.slice(0, 20)).toEqual([]);
  }, 60000);
});
