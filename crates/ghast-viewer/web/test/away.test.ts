/**
 * A page that gets no animation frames (its tab is in the background) or few of them, while the bot goes on: the real
 * worker engine, link and terrain together, with a GL that only remembers what its buffers hold.
 */
import { describe, expect, it, vi } from 'vitest';
import type { BlockTextures } from '../src/render/blocktextures.js';
import type { Device } from '../src/render/device.js';
import type { Frame } from '../src/render/frame.js';
import type { Lightmap } from '../src/render/lightmap.js';
import { Terrain } from '../src/render/terrain.js';
import { SectionList, Visibility } from '../src/render/visibility.js';
import { Engine } from '../src/world/engine.js';
import { WorldLink } from '../src/world/link.js';
import type { FromWorker, ToWorker } from '../src/world/messages.js';
import { sectionInRegion } from '../src/world/vertex.js';
import { column, random, stateFile, world } from './world/fixture.js';

// (thousands of edits are meshed for real)
vi.setConfig({ testTimeout: 30_000 });

/** Buffers of bytes;everything else takes every call and does nothing. */
function memory(): WebGL2RenderingContext {
  type Held = { bytes: Uint8Array };
  const bound = new Map<number, Held>();
  const own: Record<string, unknown> = {
    ARRAY_BUFFER: 1, ELEMENT_ARRAY_BUFFER: 2, COPY_READ_BUFFER: 3, COPY_WRITE_BUFFER: 4,
    createBuffer: (): Held => ({ bytes: new Uint8Array(0) }),
    bindBuffer: (target: number, b: Held) => { bound.set(target, b); },
    bufferData: (target: number, d: number | Uint32Array, _use: number, from = 0, n = 0) => {
      bound.get(target)!.bytes = typeof d === 'number' ? new Uint8Array(d) : new Uint8Array(d.buffer, d.byteOffset + from * 4, (n || d.length - from) * 4).slice();
    },
    copyBufferSubData: (a: number, b: number, from: number, to: number, n: number) => { bound.get(b)!.bytes.set(bound.get(a)!.bytes.subarray(from, from + n), to); },
  };
  return new Proxy(own, { get: (t, k) => t[k as string] ?? (typeof k === 'string' && /^[A-Z_0-9]+$/.test(k) ? 1 : () => ({})) }) as unknown as WebGL2RenderingContext;
}
const nothing = new Proxy({ glsl: '' }, { get: (t, k) => (k in t ? t.glsl : () => undefined) });

const f = world(), { stone, dirt, glass, water } = f.id;
type At = (x: number, y: number, z: number) => number;
const ground: At = (_x, y) => (y < 0 ? stone : 0);

class Page {
  readonly visibility = new Visibility();
  readonly link: WorldLink;
  readonly terrain: Terrain;
  /** Of the worker's messages: how many of each kind, and the sections of every batch. */
  readonly got = new Map<string, number>();
  readonly batches: number[] = [];
  readonly camera = { x: 8, y: 10, z: 8, yaw: 0, pitch: 0 };
  private readonly tasks: Array<() => void> = [];
  private now = performance.now();
  readonly engine: Engine;

  constructor() {
    const worker = { postMessage: (m: ToWorker, transfer: Transferable[] = []) => { void this.engine.receive(structuredClone(m, { transfer })); }, onmessage: null as ((e: MessageEvent) => void) | null };
    this.engine = new Engine({
      post: (m, transfer) => {
        if (m.type === 'error') throw new Error(m.message);
        this.got.set(m.type, (this.got.get(m.type) ?? 0) + 1);
        if (m.type === 'meshes') this.batches.push(m.count);
        worker.onmessage!({ data: structuredClone(m, { transfer }) as FromWorker } as MessageEvent);
      },
      later: (t) => this.tasks.push(t), after: () => () => undefined,
    });
    const { visibility } = this;
    this.link = new WorldLink(worker as unknown as Worker, {
      meshes: (m) => this.terrain.meshes(m), orders: (l) => this.terrain.orders(l), drop: (cx, cz) => this.terrain.drop(cx, cz),
      links: (cx, cz, links, drawn) => visibility.links(cx, cz, links, drawn), box: () => undefined, broken: () => undefined, refresh: () => undefined,
    });
    this.terrain = new Terrain({ gl: memory(), multiDraw: null, maxLayers: 256 } as unknown as Device, nothing as unknown as BlockTextures, nothing as unknown as Lightmap, visibility, { opaqueAt: () => false }, {
      recycle: (w) => this.link.recycle(w), want: (w) => this.link.tell(w), forget: (list) => this.link.tell({ type: 'forget', list }), again: () => undefined,
    });
  }

  /** A world of (2r + 1)² columns, and pictures until all of it is there. */
  async start(at: At, r = 3): Promise<this> {
    this.link.init({ id: '26.4.1', family: 'modern', blocks: f.data, states: stateFile(f.table), pack: new ArrayBuffer(0), biomes: [], colormaps: new ArrayBuffer(0) }, new Uint16Array(64));
    this.link.take({ type: 'world', view: r, info: { dimension: 'a', type: 'a', minY: -16, height: 32, hasSkyLight: true, hasCeiling: false, ambientLight: 0, seaLevel: 0, biomes: [] } });
    this.terrain.configure(-16, 2);
    for (let cx = -r; cx <= r; cx++) for (let cz = -r; cz <= r; cz++) this.link.take({ type: 'column', column: column(cx, cz, -16, 2, at) });
    this.link.take({ type: 'done' });
    await this.pictures(30);
    return this;
  }

  /** Lets the worker work until it has nothing left. */
  async settle(): Promise<void> {
    for (;;) {
      await new Promise((r) => setImmediate(r));
      const t = this.tasks.shift();
      if (!t) return;
      t();
    }
  }

  async pictures(n: number): Promise<void> {
    for (let i = 0; i < n; i++) {
      this.now += 50;
      this.link.look(this.camera);
      this.terrain.prepare({
        now: this.now, tick: 0, self: {}, cam: this.camera, planes: new Float32Array(24).map((_, k) => (k % 4 === 3 ? 1 : 0)), env: { air: { reach: 200 } }, visible: new SectionList(),
      } as unknown as Frame);
      await this.settle();
    }
  }

  /** One message with one change, as the bot's edits come. */
  edit(x: number, y: number, z: number, state: number): void { this.link.take({ type: 'blocks', list: [x, y, z, state] }); }

  /** What waits for the GPU: entries, batches and their bytes. */
  get held(): { entries: number; batches: number; bytes: number } {
    const { waiting } = this.terrain as unknown as { waiting: Array<{ words?: ArrayBuffer }> }, words = waiting.flatMap(w => (w.words ? [w.words] : []));
    return { entries: waiting.length, batches: words.length, bytes: words.reduce((n, w) => n + w.byteLength, 0) };
  }

  /** The quads on the GPU by section. */
  get shown(): Map<string, string> {
    const out = new Map<string, string>(), { arena } = this.terrain as unknown as { arena: import('../src/render/arena.js').Arena };
    arena.each((m, cx, sy, cz) => {
      const region = arena.region(cx >> 3, sy >> 2, cz >> 3)!, { bytes } = region.vertices.buffer as unknown as { bytes: Uint8Array };
      expect(region.meshes[sectionInRegion(cx, sy, cz)]).toBe(m);
      out.set(`${cx},${sy},${cz}`, Buffer.from(bytes.subarray(m.at * 64, (m.at + m.solid + m.cutout + m.blended) * 64)).toString('base64'));
    });
    return new Map([...out].sort());
  }
}

const field: At = (_x, y) => (y < -5 ? stone : 0);
/** `n` edits all over the middle columns, and the world they make. (Not at the borders of sections: there an edit leaves the light of a corner two blocks away as it was, as in the game.) */
function farm(n: number, seed = 1, base: At = field): { edits: Array<[number, number, number, number]>; at: At } {
  const r = random(seed), cells = new Map<string, number>(), edits: Array<[number, number, number, number]> = [];
  for (let i = 0; i < n; i++) {
    const at = (): number => (r(5) - 2) * 16 + 3 + r(10), x = at(), z = at(), y = -5, state = [dirt, stone, glass, water][r(4)];
    edits.push([x, y, z, state]);
    cells.set(`${x},${y},${z}`, state);
  }
  return { edits, at: (x, y, z) => cells.get(`${x},${y},${z}`) ?? base(x, y, z) };
}

/** Pictures until the page shows the world `at` as a page does that was never away; how many it took. */
async function untilCurrent(page: Page, at: At, r = 3): Promise<number> {
  const fresh = (await new Page().start(at, r)).shown;
  for (let n = 0; n < 100; n++) { if (same(page.shown, fresh)) return n; await page.pictures(1); }
  throw new Error('never current');
}
function same(a: Map<string, string>, b: Map<string, string>): boolean { return a.size === b.size && [...a].every(([k, v]) => b.get(k) === v); }

describe('a page without frames', () => {
  it('holds no more for thousands of edits than for a few, and shows the last of them when it is back', async () => {
    const page = await new Page().start(field), { edits, at } = farm(3000);
    let most = 0;
    page.batches.length = 0;
    for (const [i, e] of edits.entries()) {
      page.edit(...e);
      if (i % 10 === 0) await page.settle();
      most = Math.max(most, page.held.bytes);
    }
    await page.settle();
    expect(most).toBeLessThanOrEqual(8 << 20);
    expect(page.held.entries).toBeLessThanOrEqual(8);
    page.batches.length = 0;
    expect(await untilCurrent(page, at)).toBeLessThanOrEqual(2);
    // all that was late in one piece
    expect(page.batches).toEqual([25]);
    expect(page.held.entries).toBe(0);
  });

  it('is current within a few pictures also when what has changed is much', async () => {
    // half of all cells are blocks, no two of them side by side: most of a megabyte per section
    const rough: At = (x, y, z) => ((x + y + z) & 1 ? dirt : 0), page = await new Page().start(rough, 2), { edits, at } = farm(100, 1, rough);
    for (const e of edits) page.edit(...e);
    await page.settle();
    expect(page.held.batches).toBeLessThanOrEqual(8);
    expect(page.held.bytes).toBeLessThanOrEqual(8 * 4 << 20);
    const n = await untilCurrent(page, at, 2);
    expect(n).toBeLessThanOrEqual(10);
  });

  it('meshes a pile of messages that waited once, not one by one', async () => {
    const page = await new Page().start(field), { edits, at } = farm(2000, 2), before = page.batches.length;
    // (none of the buffers comes back before the last of them is taken)
    for (const e of edits) page.edit(...e);
    await page.settle();
    expect(page.batches.length - before).toBeLessThanOrEqual(10);
    expect(await untilCurrent(page, at)).toBeLessThanOrEqual(2);
  });

  it('lets columns go and come, with late edits in them, and the grid grow', async () => {
    const page = await new Page().start(field), { edits, at } = farm(1500, 3), done = new Map<string, number>();
    const now: At = (x, y, z) => done.get(`${x},${y},${z}`) ?? field(x, y, z);
    for (const [i, e] of edits.entries()) {
      page.edit(...e);
      done.set(`${e[0]},${e[1]},${e[2]}`, e[3]);
      if (i % 100 === 50) { page.link.take({ type: 'unload', cx: 1, cz: 0 }); page.link.take({ type: 'column', column: column(1, 0, -16, 2, now) }); }
      // so far away that it wants the slot of another
      if (i === 1000) page.link.take({ type: 'column', column: column(16, 0, -16, 2, now) });
      if (i % 10 === 0) await page.settle();
    }
    page.link.take({ type: 'unload', cx: 16, cz: 0 });
    page.link.take({ type: 'done' });
    await page.settle();
    expect(page.held.batches).toBeLessThanOrEqual(8);
    expect(await untilCurrent(page, at)).toBeLessThanOrEqual(6);
  });

  it('does not gather the columns the bot has walked past, and draws where it is now', async () => {
    const page = await new Page().start(field), { edits } = farm(300);
    for (const e of edits) page.edit(...e);
    await page.settle();
    // a hundred columns to the east, seven at a time
    for (let cx = 4; cx < 104; cx++) for (let cz = -3; cz <= 3; cz++) {
      page.link.take({ type: 'column', column: column(cx, cz, -16, 2, field) });
      page.link.take({ type: 'unload', cx: cx - 7, cz });
    }
    page.link.take({ type: 'done' });
    await page.settle();
    // the first batches, and the columns they have a mesh of
    expect(page.held.entries).toBeLessThanOrEqual(8 + 49);
    page.camera.x = 100 * 16 + 8;
    await page.pictures(8);
    const names = [...page.shown.keys()].map(k => +k.split(',')[0]);
    expect([names.length, Math.min(...names), Math.max(...names)]).toEqual([49, 97, 103]);
  });
});

describe('a page that looks', () => {
  it('has an edit at once and whole, without waiting for the next frame', async () => {
    const page = await new Page().start(ground), n = page.batches.length, before = page.shown;
    page.edit(15, -1, 8, 0);
    for (let i = 0; i < 5; i++) await Promise.resolve(); // no task of the worker in between
    expect(page.batches.slice(n)).toEqual([2]);
    expect([...page.shown].filter(([k, v]) => before.get(k) !== v).map(([k]) => k)).toEqual(['0,0,0', '1,0,0']);
  });

  it('that has too few frames sees the newest state of all of it, not an old one after the other', async () => {
    const page = await new Page().start(field), { edits, at } = farm(1000, 4);
    let most = 0;
    for (const [i, e] of edits.entries()) {
      page.edit(...e);
      if (i % 100 === 99) await page.pictures(1); else if (i % 10 === 9) await page.settle();
      most = Math.max(most, page.held.entries);
    }
    expect(most).toBeLessThanOrEqual(8);
    expect(await untilCurrent(page, at)).toBeLessThanOrEqual(2);
  });
});
