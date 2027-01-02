import zlib from 'node:zlib';
import { describe, expect, it } from 'vitest';
import { ALL_LINKS } from '../../src/world/connectivity.js';
import { BOX_X, BOX_Z, WorldBox, type BoxMessage } from '../../src/world/box.js';
import { Engine } from '../../src/world/engine.js';
import type { FromWorker, ToWorker } from '../../src/world/messages.js';
import { HEAD, Head } from '../../src/world/schedule.js';
import type { ColumnData } from '../../src/world/store.js';
import { readVertex } from '../../src/world/vertex.js';
import { column, random, stateFile, world, type Fixture } from './fixture.js';

type At = (x: number, y: number, z: number) => number;

/** A page that keeps what the worker sends: quads by section, links, box, … Time and slices run when it says so. */
class Page {
  readonly meshes = new Map<string, { version: number; words: Uint32Array; order: number[] | null; entities: number[]; passes: number[] }>();
  readonly batches: string[][] = [];
  readonly log: FromWorker[] = [];
  readonly engine: Engine;
  recycle = true;
  private readonly tasks: Array<() => void> = [];
  private readonly timers: Array<{ at: number; task: () => void }> = [];
  private now = 0;

  constructor(readonly f: Fixture) {
    this.engine = new Engine({
      post: m => this.receive(structuredClone(m)), later: t => this.tasks.push(t),
      after: (ms, task) => { const t = { at: this.now + ms, task }; this.timers.push(t); return () => { const i = this.timers.indexOf(t); if (i >= 0) this.timers.splice(i, 1); }; },
    });
  }

  async start(height = 32, minY = -16, epoch = 1): Promise<this> {
    await this.send({ type: 'init', id: '26.4.1', family: 'modern', blocks: this.f.data, states: stateFile(this.f.table), biomes: [], colormaps: new ArrayBuffer(0) });
    await this.send({ type: 'world', epoch, minY, height, sky: true, view: 3 });
    return this;
  }

  private receive(m: FromWorker): void {
    this.log.push(m);
    if (m.type === 'error') throw new Error(m.message);
    if (m.type === 'reset') this.meshes.clear();
    if (m.type !== 'meshes') return;
    const words = new Uint32Array(m.words), names: string[] = [];
    for (let i = 0; i < m.count; i++) {
      const h = [...m.heads.subarray(i * HEAD, i * HEAD + HEAD)], quads = h[Head.solid] + h[Head.cutout] + h[Head.blended], name = `${h[Head.cx]},${h[Head.sy]},${h[Head.cz]}`;
      names.push(name);
      this.meshes.set(name, {
        version: h[Head.version], words: words.slice(h[Head.at], h[Head.at] + quads * 16), passes: [h[Head.solid], h[Head.cutout], h[Head.blended]],
        order: h[Head.order] < 0 ? null : [...words.subarray(h[Head.order], h[Head.order] + h[Head.blended])], entities: [...words.subarray(h[Head.entities], h[Head.entities] + h[Head.entityCount] * 2)],
      });
    }
    this.batches.push(names);
    if (this.recycle) void this.engine.receive({ type: 'recycle', words: m.words });
  }

  async send(...messages: ToWorker[]): Promise<void> { for (const m of messages) await this.engine.receive(m); }

  /** Lets the worker work until it has nothing left. */
  async settle(): Promise<void> {
    for (let i = 0; i < 2000; i++) {
      await new Promise(r => setImmediate(r));
      const t = this.tasks.shift();
      if (!t) return;
      t();
    }
    throw new Error('never settles');
  }

  async wait(ms: number): Promise<void> {
    this.now += ms;
    for (const t of this.timers.splice(0)) if (t.at <= this.now) t.task(); else this.timers.push(t);
    await this.settle();
  }

  last<T extends FromWorker['type']>(type: T): Extract<FromWorker, { type: T }> | undefined { return this.log.filter(m => m.type === type).at(-1) as any; }

  async load(at: At, columns: Array<[number, number]>, more: Partial<ColumnData> = {}): Promise<void> {
    for (const [cx, cz] of columns) await this.send({ type: 'column', column: { ...column(cx, cz, -16, 2, at), ...more } });
  }

  /** The sections that show something. */
  shown(): string[] { return [...this.meshes].filter(([, m]) => m.words.length).map(([k]) => k).sort(); }
}

const SQUARE = (r: number): Array<[number, number]> => Array.from({ length: (2 * r + 1) ** 2 }, (_, i) => [i % (2 * r + 1) - r, Math.floor(i / (2 * r + 1)) - r]);

describe('the world worker', () => {
  const f = world(), { stone, dirt, torch, glass, water, chest } = f.id;
  const ground: At = (_x, y) => (y < 0 ? stone : 0);

  it('meshes a column once its neighbours are there, and the rim when nothing more comes', async () => {
    const page = await new Page(f).start();
    await page.load(ground, SQUARE(1).slice(0, 8));
    await page.settle();
    expect(page.shown()).toEqual([]);
    await page.load(ground, SQUARE(1).slice(8));
    await page.settle();
    expect(page.shown()).toEqual(['0,0,0']);
    await page.send({ type: 'done' });
    await page.settle();
    expect(page.shown()).toHaveLength(9);
    // the middle was final the first time
    expect(page.meshes.get('0,0,0')!.version).toBe(1);
    // no walls at the edge of what is loaded
    expect([...page.meshes.values()].map(m => m.words.length / 16).filter(n => n)).toEqual(new Array(9).fill(256));

    const quiet = await new Page(f).start();
    await quiet.load(ground, SQUARE(1));
    await quiet.wait(900);
    expect(quiet.shown()).toHaveLength(1);
    await quiet.wait(200);
    expect(quiet.shown()).toHaveLength(9);
  });

  it('draws what is wanted, nearest and in view first', async () => {
    const page = await new Page(f).start();
    const data = new Uint8Array(25 * 2);
    // width 5 from (-2, -2), two rows: one in view, two reached
    const at = (cx: number, cz: number): number => (cx + 2 + 5 * (cz + 2)) * 2;
    data[at(1, 1)] = 2; data[at(0, 0)] = 1; data[at(-1, 0)] = 1;
    await page.send({ type: 'want', cx: -2, cz: -2, width: 5, data }, { type: 'camera', x: 8, y: 2, z: 8 });
    await page.load(ground, SQUARE(2));
    await page.settle();
    expect(page.batches.flat()).toEqual(['1,0,1', '0,0,0', '-1,0,0']);
    data[at(1, 0)] = 1;
    await page.send({ type: 'want', cx: -2, cz: -2, width: 5, data });
    await page.settle();
    expect(page.batches.flat().at(-1)).toBe('1,0,0');
    expect(page.batches.flat()).toHaveLength(4);
  });

  it('sends an edit at once and whole: the block, what borders on it and what its light reaches', async () => {
    const page = await new Page(f).start();
    await page.load(ground, SQUARE(2));
    await page.settle();
    const before = page.batches.length;
    // no slice in between: the answer is there when the message is taken
    await page.send({ type: 'blocks', list: [15, -1, 8, 0] });
    expect(page.batches.slice(before)).toHaveLength(1);
    expect(page.batches.at(-1)!.sort()).toEqual(['0,0,0', '1,0,0']);
    await page.send({ type: 'blocks', list: [8, 0, 8, torch] });
    expect(page.batches).toHaveLength(before + 2);
    // light 14 goes 13 blocks on
    expect(page.batches.at(-1)!.length).toBeGreaterThanOrEqual(6);
    const lit = (name: string): number => Math.max(...Array.from({ length: page.meshes.get(name)!.words.length / 4 }, (_, v) => readVertex(page.meshes.get(name)!.words, v).block));
    expect(lit('0,0,0')).toBe(13); // the ground below the torch, its cell being 14 and the ones around 13
    expect(lit('1,0,0')).toBeGreaterThan(4);
    await page.send({ type: 'blocks', list: [8, 0, 8, 0] });
    expect(lit('0,0,0')).toBe(0);
    expect(lit('1,0,0')).toBe(0);
  });

  it('ends up with the same picture whatever the way there', async () => {
    const r = random(4), kinds = [0, 0, stone, dirt, torch, glass, water, f.id.slab], cells = new Map<string, number>();
    const at: At = (x, y, z) => cells.get(`${x},${y},${z}`) ?? ((x * 7 + y * 5 + z * 3) % 11 < 4 && y < 6 ? dirt : 0);
    const edited = await new Page(f).start();
    await edited.load(at, SQUARE(2));
    await edited.settle();
    for (let i = 0; i < 25; i++) {
      const list: number[] = [];
      for (let k = r(6); k >= 0; k--) { const x = r(48) - 16, y = r(24) - 16, z = r(48) - 16, n = kinds[r(kinds.length)]; list.push(x, y, z, n); cells.set(`${x},${y},${z}`, n); }
      await edited.send({ type: 'blocks', list });
      if (i % 5 === 0) await edited.settle();
    }
    await edited.settle();
    const fresh = await new Page(f).start();
    await fresh.load(at, SQUARE(2).reverse());
    await fresh.settle();
    expect(edited.shown()).toEqual(fresh.shown());
    // (vanilla does not look two blocks past a border after an edit; nor does this: such corners may differ)
    let same = 0;
    for (const k of fresh.shown()) if (Buffer.compare(Buffer.from(edited.meshes.get(k)!.words.buffer), Buffer.from(fresh.meshes.get(k)!.words.buffer)) === 0) same++;
    expect(same / fresh.shown().length).toBeGreaterThan(0.7);
    for (const k of fresh.shown()) expect(edited.meshes.get(k)!.passes).toEqual(fresh.meshes.get(k)!.passes);
  });

  it('holds back while the page has four batches, but not an edit', async () => {
    const page = await new Page(f).start();
    page.recycle = false;
    const data = new Uint8Array(9 * 9 * 2);
    await page.load(ground, SQUARE(4));
    for (let i = 0; i < 6; i++) {
      // one section more every time makes one batch each
      data[(4 + i % 3 - 1 + 9 * (4 + Math.floor(i / 3))) * 2] = 1;
      await page.send({ type: 'want', cx: -4, cz: -4, width: 9, data: data.slice() });
      await page.settle();
    }
    expect(page.batches).toHaveLength(4);
    await page.send({ type: 'blocks', list: [0, -1, 0, 0] });
    expect(page.batches).toHaveLength(5);
    await page.send({ type: 'recycle', words: new ArrayBuffer(8) }, { type: 'recycle', words: new ArrayBuffer(8) });
    await page.settle();
    expect(page.batches).toHaveLength(6);
  });

  it('lets edits wait too when the page has eight, and then sends all they touched together and first', async () => {
    const page = await new Page(f).start();
    await page.send({ type: 'box', on: true });
    await page.load(ground, SQUARE(3));
    await page.settle();
    page.recycle = false;
    const n = page.batches.length, broken = (): number => page.log.filter(m => m.type === 'broken').length;
    for (let i = 0; i < 8; i++) await page.send({ type: 'blocks', list: [i, -1, 8, 0] });
    expect([page.batches.length - n, broken()]).toEqual([8, 8]);
    for (let i = 0; i < 50; i++) await page.send({ type: 'blocks', list: [i % 40 - 12, -2, 8, i % 2 ? dirt : 0] });
    await page.send({ type: 'options', options: {} });
    await page.settle();
    // (nor does what will only be seen later break before one's eyes)
    expect([page.batches.length - n, broken()]).toEqual([8, 8]);
    await page.send({ type: 'recycle', words: new ArrayBuffer(8) });
    await page.settle();
    expect(page.batches).toHaveLength(n + 9);
    expect(page.batches.at(-1)!.sort()).toEqual(['-1,0,0', '0,0,0', '1,0,0']);
    // an edit takes with it what is late
    await page.send({ type: 'blocks', list: [-20, -1, 8, 0] }, { type: 'recycle', words: new ArrayBuffer(8) });
    await page.send({ type: 'blocks', list: [24, -1, 24, 0] });
    expect(page.batches.at(-1)!.sort()).toEqual(['-2,0,0', '1,0,1']);
  });

  it('leaves the neighbours of a column that goes alone', async () => {
    const page = await new Page(f).start();
    await page.load(ground, SQUARE(2));
    await page.settle();
    const n = page.batches.length;
    await page.send({ type: 'unload', cx: 1, cz: 0 });
    await page.settle();
    expect(page.batches).toHaveLength(n);
    expect(page.last('drop')).toMatchObject({ cx: 1, cz: 0, epoch: 1 });
    // it comes back: itself and what was drawn beside it
    await page.load(ground, [[1, 0]]);
    await page.settle();
    expect(page.batches.slice(n).flat()).toContain('1,0,0');
    expect(page.batches.slice(n).flat()).toContain('0,0,0');
  });

  it('takes a column that comes again as edits when little has changed', async () => {
    const page = await new Page(f).start();
    await page.load(ground, SQUARE(2));
    await page.settle();
    const n = page.batches.flat().length;
    await page.load((x, y, z) => (x === 8 && y === 0 && z === 8 ? glass : ground(x, y, z)), [[0, 0]]);
    await page.settle();
    expect(page.batches.flat().slice(n)).toEqual(['0,0,0', '0,1,0']);
    expect(page.meshes.get('0,1,0')!.passes[1]).toBe(5);
  });

  describe('a column that comes again with other biomes', () => {
    const grass: At = (_x, y) => (y < 0 ? f.id.grass_block : 0);
    /** All columns in biome 0, and the middle one again in biome `id` with the blocks `at`. */
    async function again(kind: 'column' | 'cells', id: number, at: At): Promise<{ page: Page; meshed: string[] }> {
      const page = new Page(f), of = (n: number): ColumnData['biomes'] => (kind === 'column' ? { kind, ids: new Uint8Array(256).fill(n) } : { kind, sections: [n, new Uint8Array(64).fill(n)] });
      const biomes = [0xff0000, 0x00ff00].map((color, n) => ({ id: n, name: `b${n}`, temperature: 0.5, downfall: 0.5, water: color, grass: color, foliage: color }));
      await page.send({ type: 'init', id: '26.4.1', family: 'modern', blocks: f.data, states: stateFile(f.table), biomes, colormaps: new ArrayBuffer(0) });
      await page.send({ type: 'world', epoch: 1, minY: -16, height: 32, sky: true, view: 3 });
      await page.load(grass, SQUARE(2), { biomes: of(0) });
      await page.settle();
      const n = page.batches.flat().length;
      await page.load(at, [[0, 0]], { biomes: of(id) });
      await page.settle();
      return { page, meshed: page.batches.flat().slice(n) };
    }
    /** Corners of a section that are all green. */
    const green = (page: Page, name: string): number => { const { words } = page.meshes.get(name)!; let n = 0; for (let v = 0; v < words.length / 4; v++) { const { r, g } = readVertex(words, v); if (g > 0 && r === 0) n++; } return n; };

    it('has their colours, and its neighbours the blend', async () => {
      const one: At = (x, y, z) => (x === 8 && y === 0 && z === 8 ? stone : grass(x, y, z));
      for (const kind of ['column', 'cells'] as const) for (const at of [grass, one]) {
        const { page, meshed } = await again(kind, 1, at);
        expect(green(page, '0,0,0')).toBeGreaterThan(500);
        expect(green(page, '1,0,0')).toBe(0);
        expect(meshed).toEqual(expect.arrayContaining(SQUARE(1).map(([x, z]) => `${x},0,${z}`)));
      }
    });

    it('costs nothing when they are the same', async () => {
      for (const kind of ['column', 'cells'] as const) expect((await again(kind, 0, grass)).meshed).toEqual([]);
    });
  });

  it('says nothing of an old world after a new one has begun', async () => {
    const page = await new Page(f).start();
    await page.load(ground, SQUARE(2));
    const log = page.log.length;
    await page.send({ type: 'reset', epoch: 2 });
    await page.settle();
    expect(page.log.slice(log).map(m => [m.type, m.epoch])).toEqual([['reset', 2]]);
    await page.load(ground, SQUARE(1));
    await page.settle();
    expect(page.shown()).toEqual(['0,0,0']);
    expect(page.log.at(-1)!.epoch).toBe(2);
  });

  it('tells which sides see each other, and when that changes', async () => {
    const page = await new Page(f).start();
    await page.load((_x, y) => (y === -8 ? stone : 0), SQUARE(1));
    const l = page.last('links')!;
    expect([...l.drawn]).toEqual([1, 0]);
    expect(l.links[1]).toBe(ALL_LINKS);
    expect(l.links[0]).not.toBe(ALL_LINKS);
    await page.send({ type: 'blocks', list: [3, -8, 3, 0] });
    expect(page.last('links')).toMatchObject({ cx: 0, cz: 0 });
    expect(page.last('links')!.links[0]).toBe(ALL_LINKS);
  });

  it('orders blended quads for the camera and again when it moves', async () => {
    const page = await new Page(f).start();
    await page.send({ type: 'camera', x: -20, y: 2, z: 4 });
    await page.load((x, y, z) => (y === 0 && z === 4 && x >= 0 && x < 16 && x % 4 === 0 ? water : 0), SQUARE(1));
    await page.settle();
    const m = page.meshes.get('0,1,0')!, quads = m.passes[2], x = (q: number): number => readVertex(m.words, q * 4).x;
    expect([...m.order!].sort((a, b) => a - b)).toEqual([...Array(quads).keys()]);
    expect(x(m.order![0])).toBeGreaterThan(x(m.order!.at(-1)!));
    await page.send({ type: 'camera', x: 40, y: 2, z: 4 });
    const list = page.last('orders')!.list;
    expect([...list.subarray(0, 5)]).toEqual([0, 1, 0, m.version, quads]);
    expect(x(list[5])).toBeLessThan(x(list.at(-1)!));
  });

  it('knows block entities, entity blocks and where the rain stops', async () => {
    const page = await new Page(f).start();
    await page.load((x, y, z) => (x === 3 && y === 0 && z === 4 ? chest : ground(x, y, z)), SQUARE(1), { tiles: [{ x: 3, y: 0, z: 4, data: { kind: 'beacon', levels: 1 } }] });
    await page.settle();
    expect(page.meshes.get('0,1,0')!.entities).toEqual([3 | 4 << 4, chest]);
    const tiles = page.log.filter(m => m.type === 'tiles' && m.cx === 0 && m.cz === 0) as any[];
    expect(tiles.at(-1).tiles).toEqual([{ x: 3, y: 0, z: 4, state: chest, data: { kind: 'beacon', levels: 1 } }]);
    const heights = (): any => (page.log.filter(m => m.type === 'heights' && m.cx === 0 && m.cz === 0) as any[]).at(-1);
    expect([heights().top[0], heights().top[3 | 4 << 4]]).toEqual([0, 1]);
    // the block goes, and its data with it
    await page.send({ type: 'blocks', list: [3, 0, 4, 0] });
    expect(page.last('tiles')).toMatchObject({ cx: 0, cz: 0, tiles: [] });
    expect(heights().top[3 | 4 << 4]).toBe(0);
    await page.send({ type: 'tiles', list: [{ x: 3, y: 0, z: 4, data: { kind: 'beacon', levels: 3 } }] });
    expect(page.last('tiles')!.tiles).toHaveLength(1);
  });

  it('forgets what a block entity knew when the server says so, with the block as it was', async () => {
    const page = await new Page(f).start(), at = (x: number, y: number, z: number): number => (y === 0 && z === 4 && (x === 3 || x === 5) ? chest : ground(x, y, z));
    const beacon = (x: number, levels: number): any => ({ x, y: 0, z: 4, data: { kind: 'beacon', levels } }), now = (): any[] => (page.log.filter(m => m.type === 'tiles' && m.cx === 0 && m.cz === 0) as any[]).at(-1).tiles.map((t: any) => [t.x, t.data.levels]);
    await page.load(at, SQUARE(1), { tiles: [beacon(3, 1), beacon(5, 2)] });
    await page.settle();
    expect(now()).toEqual([[3, 1], [5, 2]]);
    // broken and set again within a tick: the same state, and nothing to know
    await page.send({ type: 'blocks', list: [3, 0, 4, chest] });
    await page.send({ type: 'tiles', list: [{ x: 3, y: 0, z: 4, data: null }] });
    expect(now()).toEqual([[5, 2]]);
    // the column comes again without an unload, as after a death
    await page.load(at, [[0, 0]], { tiles: [beacon(3, 4)] });
    expect(now()).toEqual([[3, 4]]);
    await page.load(at, [[0, 0]]);
    expect(now()).toEqual([]);
  });

  it('answers what light and which block is where', async () => {
    const page = await new Page(f).start();
    await page.load((x, y, z) => (x === 0 && y === 3 && z === 0 ? torch : ground(x, y, z)), SQUARE(1));
    await page.send({ type: 'ask', id: 7, at: Int32Array.of(0, 4, 0, 0, -5, 0, 500, 0, 0) });
    const a = page.last('answer')!;
    expect(a.id).toBe(7);
    expect([...a.light]).toEqual([0xfd, 0, 0xf0]);
    expect([...a.states]).toEqual([0, stone, 0]);
  });

  it('reads columns as they come over the wire', async () => {
    const page = await new Page(f).start();
    // bottom section -1: stone below a layer of four states packed in two bits, biomes flat, no tiles
    const cells: number[] = [2, 4, 0, 0, 0, stone, 0, dirt, 0, glass, 0], data = new Uint8Array(1024);
    for (let i = 0; i < 256; i++) data[i] = 0b01010101; // the four lowest layers: stone
    for (let i = 0; i < 64; i++) data[256 + i] = 0b11100100;
    const body = Uint8Array.from([255, 2, ...cells, ...data, 0, 1, 0, 0, 0, 1, 0, 1, 0, 1, 0, 0, 0]);
    for (const [cx, cz] of SQUARE(1)) await page.send({ type: 'chunk', cx, cz, deflated: true, body: new Uint8Array(zlib.deflateRawSync(body)) });
    await page.send({ type: 'ask', id: 1, at: Int32Array.of(0, -16, 0, 0, -12, 0, 1, -12, 0, 2, -12, 0, 3, -12, 0, 0, 0, 0) });
    expect([...page.last('answer')!.states]).toEqual([stone, 0, stone, dirt, glass, 0]);
  });

  it('sends the box around the camera when it is wanted', async () => {
    const page = await new Page(f).start();
    await page.send({ type: 'camera', x: 8.5, y: 2.5, z: 8.5 });
    await page.load((x, y, z) => (x === 12 && y === 2 && z === 8 ? f.id.slab : x === 8 && y === 2 && z === 11 ? f.id.cobweb : x === 8 && y === 2 && z === 5 ? f.id.chorus_flower : x === 4 && y === 0 ? f.id.short_grass : x === 8 && y === 0 && z === 12 ? torch : ground(x, y, z)), SQUARE(2));
    await page.wait(500);
    expect(page.last('box')).toBeUndefined();
    await page.send({ type: 'box', on: true });
    await page.wait(0);
    const m = page.last('box') as BoxMessage, box = new WorldBox(f.data.shapes);
    expect([m.ox, m.oy, m.oz]).toEqual([8 - BOX_X / 2, 2 - 12, 8 - BOX_Z / 2]);
    box.set(m);
    expect(box.shapeAt(12, 2, 8)).toBe(8);
    expect(box.blocked(12.5, 2.4, 8.5)).toBe(true);
    expect(box.blocked(12.5, 2.6, 8.5)).toBe(false);
    expect(box.lightAt(8.5, 1.5, 12.5)).toBe(0xfd);
    expect([box.stateAt(8, 0, 12), box.stateAt(12, 2, 8), box.stateAt(9, 5, 9), box.stateAt(8, 40, 8)]).toEqual([torch, f.id.slab, 0, -1]);
    // the crosshair: along x to the slab, by its outline; over it: nothing in reach
    expect(box.cast(8.5, 2.25, 8.5, 1, 0, 0, 5)).toEqual({ x: 12, y: 2, z: 8, side: 4, t: 3.5 });
    expect(box.cast(8.5, 2.75, 8.5, 1, 0, 0, 5)).toBeNull();
    expect(box.cast(8.5, 2.25, 8.5, 0, -1, 0, 5)).toEqual({ x: 8, y: -1, z: 8, side: 1, t: 2.25 });
    // grass is in the crosshair but not in the way of the camera
    expect(box.cast(8.5, 0.5, 8.5, -1, 0, 0, 6)).toMatchObject({ x: 4 });
    expect(box.cast(8.5, 0.5, 8.5, -1, 0, 0, 6, true)).toBeNull();
    expect(box.outlineOf(4, 0, 8)[0][3]).not.toBe(1);
    // nor is a cobweb, solid as it is
    expect(box.cast(8.5, 2.5, 8.5, 0, 0, 1, 6)).toMatchObject({ z: 11 });
    expect(box.cast(8.5, 2.5, 8.5, 0, 0, 1, 6, true)).toBeNull();
    expect(box.shapeAt(8, 2, 11)).toBe(0);
    // and a chorus flower is, solid or not
    expect(box.cast(8.5, 2.5, 8.5, 0, 0, -1, 6, true)).toMatchObject({ z: 5 });
    // a change in it comes after a moment, and what broke at once
    const n = page.log.filter(l => l.type === 'box').length;
    await page.send({ type: 'blocks', list: [12, 2, 8, 0] });
    expect(page.last('broken')!.list).toEqual([12, 2, 8, f.id.slab]);
    await page.wait(200);
    expect(page.log.filter(l => l.type === 'box')).toHaveLength(n + 1);
    // inside rock, in the open, and nobody knows
    expect([box.opaqueAt(8, -3, 8), box.opaqueAt(12, 2, 8), box.opaqueAt(8, 5, 8), box.opaqueAt(500, 0, 0)]).toEqual([true, false, false, false]);
  });

  it('puts the box where the page wants it, and into a new world without being asked again', async () => {
    const page = await new Page(f).start(), corner = (): number[] => { const m = page.last('box')!; return [m.ox, m.oy, m.oz]; };
    await page.send({ type: 'box', on: true }, { type: 'camera', x: 8, y: 9, z: 28, box: [8, 1, 8] });
    await page.load(ground, SQUARE(1));
    await page.wait(200);
    expect(corner()).toEqual([8 - BOX_X / 2, 1 - 12, 8 - BOX_Z / 2]);
    // the camera swings around the same place: nothing new
    const n = page.log.filter(l => l.type === 'box').length;
    await page.send({ type: 'camera', x: 28, y: 9, z: 8, box: [8, 1, 8] });
    await page.wait(200);
    expect(page.log.filter(l => l.type === 'box')).toHaveLength(n);
    await page.send({ type: 'reset', epoch: 2 });
    await page.load(ground, SQUARE(1));
    await page.wait(200);
    expect(page.last('box')).toMatchObject({ epoch: 2, ox: 8 - BOX_X / 2 });
  });

  it('meshes what is wanted again when the page has lost it', async () => {
    const page = await new Page(f).start(), data = new Uint8Array(25 * 2).fill(1);
    await page.send({ type: 'want', cx: -2, cz: -2, width: 5, data });
    await page.load(ground, SQUARE(2));
    await page.settle();
    expect(page.shown()).toHaveLength(9);
    // only the middle is wanted now
    const one = new Uint8Array(25 * 2);
    one[(2 + 5 * 2) * 2] = 1;
    const n = page.batches.flat().length;
    await page.send({ type: 'want', cx: -2, cz: -2, width: 5, data: one }, { type: 'options', options: {} });
    await page.settle();
    expect(page.batches.flat().slice(n)).toEqual(['0,0,0']);
    // the others follow as soon as they are wanted
    await page.send({ type: 'want', cx: -2, cz: -2, width: 5, data });
    await page.settle();
    expect(page.batches.flat().slice(n)).toHaveLength(9);
  });

  describe('a mesh the page has thrown away', () => {
    const all = new Uint8Array(25 * 2).fill(1), none = new Uint8Array(25 * 2), want = (data: Uint8Array): ToWorker => ({ type: 'want', cx: -2, cz: -2, width: 5, data: data.slice() });
    const forget = (...list: number[]): ToWorker => ({ type: 'forget', list: Int32Array.from(list) });
    // a few blocks of water on the ground of the middle column
    const pond: At = (x, y, z) => (y === 0 && z === 4 && x >= 0 && x < 16 && x % 4 === 0 ? water : ground(x, y, z));
    const drawn = async (): Promise<Page> => {
      const page = await new Page(f).start();
      await page.send(want(all), { type: 'camera', x: -20, y: 2, z: 4 });
      await page.load(pond, SQUARE(2));
      await page.settle();
      expect(page.shown()).toHaveLength(10);
      page.log.length = page.batches.length = 0;
      return page;
    };

    it('comes again when it is wanted, with a higher version', async () => {
      const page = await drawn(), before = page.meshes.get('0,1,0')!;
      await page.send(want(none), forget(0, 1, 0));
      await page.settle();
      expect(page.log).toEqual([]);
      await page.send(want(all));
      await page.settle();
      expect(page.batches).toEqual([['0,1,0']]);
      const again = page.meshes.get('0,1,0')!;
      expect(again.version).toBeGreaterThan(before.version);
      expect(again.words).toEqual(before.words);
      // and at once when the page wants it as it is
      await page.send(forget(0, 1, 0));
      await page.settle();
      expect(page.batches).toEqual([['0,1,0'], ['0,1,0']]);
    });

    it('is not spoken of before: no orders, no edits', async () => {
      const page = await drawn();
      await page.send({ type: 'camera', x: 40, y: 2, z: 4 });
      expect(page.last('orders')).toBeDefined();
      page.log.length = 0;
      await page.send(want(none), forget(0, 1, 0, 0, 0, 0), { type: 'camera', x: -20, y: 2, z: 4 }, { type: 'blocks', list: [4, 0, 4, stone] });
      await page.settle();
      expect(page.log.filter(m => m.type === 'orders' || m.type === 'meshes')).toEqual([]);
      // the edit is in the mesh that comes
      const passes = page.meshes.get('0,1,0')!.passes;
      await page.send(want(all));
      await page.settle();
      expect(page.batches.flat().sort()).toEqual(['0,0,0', '0,1,0']);
      expect(page.meshes.get('0,1,0')!.passes[0]).toBe(passes[0] + 5);
      expect(page.meshes.get('0,1,0')!.passes[2]).toBeLessThan(passes[2]);
    });

    it('does not wait for a neighbour that has gone since', async () => {
      const page = await drawn();
      await page.send(want(none), forget(0, 1, 0, 0, 0, 0), { type: 'unload', cx: 1, cz: 0 }, want(all));
      await page.settle();
      expect(page.batches.flat().sort()).toEqual(['0,0,0', '0,1,0']);
    });

    it('may be one the worker does not know', async () => {
      const page = await drawn();
      await page.send(forget(9, 0, 9, 0, 2, 0, 0, -1, 0, 2, 0, 2, 0, 1));
      await page.settle();
      expect(page.log).toEqual([]);
    });
  });
});
