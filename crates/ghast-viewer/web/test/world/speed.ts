/**
 * How fast the world engine is on a real world, bundled as the page's worker is (vitest runs modules several times
 * slower), and whether a change left its meshes as they were: every line ends with a checksum of them. It needs a
 * recording and the data of its version; neither is in the repository:
 *
 *   npx esbuild test/world/speed.ts --bundle --minify --platform=node --format=esm --outfile=<tmp>/speed.mjs
 *   node <tmp>/speed.mjs <recording> <folder> [rounds]
 *
 * `folder` holds `blocks.json`, `states.bin`, `biomes.json` and `colormaps.bin` as the bot builds them. Recordings of
 * wire revision 1 have the blocks of 1.8.9.
 */
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import type { BlocksFile, Family } from '../../src/shared/data.js';
import { connect } from '../../src/world/connectivity.js';
import { Engine } from '../../src/world/engine.js';
import { Legacy18 } from '../../src/world/legacy18.js';
import { Light, Touched } from '../../src/world/light.js';
import { WorldLink } from '../../src/world/link.js';
import { Mesher } from '../../src/world/mesher.js';
import type { ToWorker } from '../../src/world/messages.js';
import { Pad } from '../../src/world/pad.js';
import { HEAD, Head } from '../../src/world/schedule.js';
import { AIR, readStateTable, States } from '../../src/world/states.js';
import { cellOf, Has, Store, type ColumnData } from '../../src/world/store.js';
import { BiomeColors, biomesById, Tints } from '../../src/world/tint.js';
import { columnsOf } from './recording.js';

const [, , recording, folder, rounds = '3'] = process.argv;
const cpu = (): number => { const c = process.cpuUsage(); return (c.user + c.system) / 1000; };

const file = (name: string): string => path.join(folder, name), bytes = (name: string): ArrayBuffer => new Uint8Array(fs.readFileSync(file(name))).buffer;
const json = (name: string): any => JSON.parse(fs.readFileSync(file(name), 'utf8'));
const { columns, pose, id = '1.8.9', info, view } = columnsOf(recording), set = { data: json('blocks.json') as BlocksFile, table: readStateTable(bytes('states.bin')) };
const family: Family = /^1\.(8|12)\b/.test(id) ? 'legacy' : id.startsWith('1.16') ? 'classic' : 'modern';
const fresh = (c: ColumnData): ColumnData => ({ ...c, sections: c.sections.map(s => s && { ...s, cells: s.cells?.slice() ?? null }) });

/** The world as the page's link tells the worker of it. */
function begin(): Extract<ToWorker, { type: 'world' }> {
  const sent: ToWorker[] = [], none = (): void => {};
  if (!info) return { type: 'world', epoch: 1, minY: 0, height: 256, sky: true, view };
  const link = new WorldLink({ postMessage: (m: ToWorker) => { sent.push(m); }, onmessage: null }, { meshes: none, orders: none, links: none, drop: none, box: none, broken: none, refresh: none });
  link.init({ id, family, blocks: set.data, states: new ArrayBuffer(0), pack: new ArrayBuffer(0), biomes: [], colormaps: new ArrayBuffer(0) }, new Uint16Array(0));
  link.take({ type: 'world', info, view });
  return sent.find(m => m.type === 'world') as Extract<ToWorker, { type: 'world' }>;
}
const world = begin(), rows = world.height >> 4;
console.log(`${id}: ${columns.length} columns of ${rows} sections, ${world.zoomSeed === undefined ? 'no blurred biomes' : `blurred biomes${world.zoomFlat ? ', the same at every height' : ''}`}`);
const colors = new BiomeColors(biomesById(json('biomes.json').biomes, world.biomes), new Uint8Array(bytes('colormaps.bin')), family === 'legacy');

// the first round is what a page sees: nothing compiled yet
for (let round = 0; round < +rounds; round++) {
  const states = new States(set.data, set.table, id, family), look = family === 'legacy' ? new Legacy18(states, !id.startsWith('1.8')) : null, store = new Store(states);
  const dimension = { minY: world.minY, rows, sky: world.sky, zoomSeed: world.zoomSeed, zoomFlat: world.zoomFlat };
  store.configure(dimension, view);
  const touched = new Touched(store), light = new Light(store, touched), tints = new Tints(store, colors);
  tints.setRadius(family === 'legacy' ? 1 : 2);
  const mesher = new Mesher(states, tints, look), pad = new Pad(states), data = columns.map(fresh);
  let t = cpu();
  const slots = data.map(c => store.load(c));
  const load = cpu() - t;
  t = cpu();
  light.add(...slots);
  const lit = cpu() - t;
  touched.drain(() => {});
  // the same column by column, as they come over the wire
  const other = new Store(states);
  other.configure(dimension, view);
  const byOne = new Light(other, new Touched(other)), again = columns.map(fresh);
  t = cpu();
  for (const c of again) byOne.add(other.load(c));
  const litByOne = cpu() - t - load;
  t = cpu();
  for (const s of slots) for (let sy = 0; sy < rows; sy++) connect(store, s * rows + sy);
  const linked = cpu() - t;
  t = cpu();
  let sections = 0, fill = 0;
  const quads = [0, 0, 0], meshes: Uint32Array[] = [];
  for (const slot of slots) for (let sy = 0; sy < rows; sy++) {
    const s = slot * rows + sy;
    if (!(store.has[s] & Has.Drawn)) continue;
    const f = performance.now();
    pad.fill(store, s);
    fill += performance.now() - f;
    const m = mesher.mesh(pad);
    sections++;
    for (let p = 0; p < 3; p++) { const words = m.passes[p].slice(); quads[p] += words.length / 16; meshes.push(words); }
    meshes.push(m.entities.slice());
  }
  const meshed = cpu() - t, total = quads[0] + quads[1] + quads[2], sum = crypto.createHash('sha256');
  for (const m of meshes) sum.update(String(m.length)).update(m);
  console.log(`round ${round}: store ${load.toFixed(0)} ms, light ${lit.toFixed(0)} ms (one by one ${litByOne.toFixed(0)}), links ${linked.toFixed(0)} ms, ${sections} sections meshed in ${meshed.toFixed(0)} ms (pad ${fill.toFixed(0)}), quads ${quads}, ${(total * 64 / 1048576).toFixed(1)} MB, ${states.count} states, ${sum.digest('hex').slice(0, 16)}`);

  // digging: along the surface at the bot, then somewhere below
  const dig = (label: string, blocks: Array<[number, number, number]>): void => {
    const times: number[] = [];
    let again = 0;
    for (const [x, y, z] of blocks) {
      const t0 = performance.now(), s = store.section(x, y, z);
      if (s < 0) continue;
      const cell = cellOf(x, y - store.minY, z), before = store.set(s, cell, AIR);
      touched.mark(s, cell);
      light.change(s, cell, before, AIR);
      connect(store, s);
      const dirty = new Set<number>();
      touched.drain(d => { if (store.has[d] & Has.Drawn) dirty.add(d); });
      for (const d of dirty) { pad.fill(store, d); mesher.mesh(pad); }
      again += dirty.size;
      times.push(performance.now() - t0);
    }
    times.sort((a, b) => a - b);
    if (times.length) console.log(`  ${label}: median ${times[times.length >> 1].toFixed(2)} ms, worst ${times[times.length - 1].toFixed(2)} ms, ${(again / times.length).toFixed(1)} sections`);
  };
  const [x, y, z] = pose.map(Math.floor);
  dig('dug at the surface', Array.from({ length: 16 }, (_, i) => [x + i * 3, y - 1, z + i]));
  dig('dug below ground', Array.from({ length: 16 }, (_, i) => [x - i * 3, 40, z + i]));
}

// all of it through the worker's messages, a page that wants everything, columns as fast as they can be taken
{
  let quads = 0, sections = 0, batches = 0, meshMs = 0, task: (() => void) | null = null;
  const last = new Map<string, Uint32Array>(), heights = new Map<string, Uint16Array>();
  const engine: Engine = new Engine({
    post(m) {
      if (m.type === 'error') throw new Error(m.message);
      if (m.type === 'stats') meshMs = m.meshMs;
      if (m.type === 'heights') heights.set(`${m.cx},${m.cz}`, m.biomes.slice());
      if (m.type !== 'meshes') return;
      batches++;
      sections += m.count;
      const words = new Uint32Array(m.words);
      for (let i = 0; i < m.count; i++) {
        const h = m.heads.subarray(i * HEAD, i * HEAD + HEAD), n = h[Head.solid] + h[Head.cutout] + h[Head.blended];
        quads += n;
        last.set(`${h[Head.cx]},${h[Head.sy]},${h[Head.cz]}`, words.slice(h[Head.at], h[Head.at] + n * 16));
      }
      void engine.receive({ type: 'recycle', words: m.words });
    },
    later(t) { task = t; },
    after: () => () => {},
  });
  const work = async (): Promise<void> => { for (;;) { await new Promise(r => setImmediate(r)); const t = task; if (!t) return; task = null; t(); } };
  await engine.receive({ type: 'init', id, family, blocks: set.data, states: bytes('states.bin'), biomes: json('biomes.json').biomes, colormaps: bytes('colormaps.bin') });
  await engine.receive(world);
  await engine.receive({ type: 'camera', x: pose[0], y: pose[1], z: pose[2] });
  const t = cpu();
  for (const c of columns.map(fresh)) { await engine.receive({ type: 'column', column: c }); await work(); }
  await engine.receive({ type: 'done' });
  await work();
  const took = cpu() - t, sum = crypto.createHash('sha256');
  for (const [k, m] of [...last, ...heights].sort((a, b) => (a[0] < b[0] ? -1 : 1))) sum.update(`${k} ${m.length}`).update(m);
  console.log(`through the worker: ${took.toFixed(0)} ms, ${meshMs.toFixed(0)} of it meshing, ${sections} meshes in ${batches} batches, ${quads} quads, ${sum.digest('hex').slice(0, 16)}`);
  const times: number[] = [];
  for (let i = 0; i < 16; i++) {
    const t0 = performance.now();
    await engine.receive({ type: 'blocks', list: [Math.floor(pose[0]) + 1, Math.floor(pose[1]) - 1 - i, Math.floor(pose[2]), 0] });
    times.push(performance.now() - t0);
  }
  console.log(`  digging down: ${times.map(v => v.toFixed(1)).join(' ')} ms`);
}
