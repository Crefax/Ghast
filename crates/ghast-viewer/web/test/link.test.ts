/** The page's side of the world worker (world/link.ts) with a worker the test plays, and old recordings (world/revision1.ts). */
import zlib from 'node:zlib';
import { beforeEach, describe, expect, it } from 'vitest';
import { encodeColumn } from '../src/shared/protocol.js';
import type { WorldInfo } from '../src/shared/protocol2.js';
import type { DataSet } from '../src/world/dataset.js';
import { WorldLink, type WorldMessage } from '../src/world/link.js';
import type { FromWorker, ToWorker } from '../src/world/messages.js';
import { Revision1 } from '../src/world/revision1.js';
import { HEAD } from '../src/world/schedule.js';

let sent: ToWorker[], got: string[], worker: { postMessage(m: ToWorker): void; onmessage: ((e: MessageEvent) => void) | null }, link: WorldLink;
const types = (): string[] => sent.map(m => m.type);
const data = (family: DataSet['family'], id = '26.4.1'): DataSet => ({ id, family, blocks: {} as DataSet['blocks'], states: new ArrayBuffer(0), pack: new ArrayBuffer(0), biomes: [], colormaps: new ArrayBuffer(0) });
const world = (more: Partial<WorldInfo> = {}): WorldMessage => ({
  type: 'world', view: 6, info: { dimension: 'minecraft:overworld', type: 'minecraft:overworld', minY: -64, height: 384, hasSkyLight: true, hasCeiling: false, ambientLight: 0, seaLevel: 63, biomes: [{ name: 'minecraft:desert' }], ...more },
});
const last = <T extends ToWorker['type']>(type: T): Extract<ToWorker, { type: T }> => sent.filter(m => m.type === type).at(-1) as Extract<ToWorker, { type: T }>;
/** Without its epoch (the current one is used). */
const say = (m: object, epoch = last('world').epoch): void => worker.onmessage!({ data: { epoch, ...m } as unknown as FromWorker } as MessageEvent);
const meshes = (cx: number, entities: number[]): object => {
  const words = new Uint32Array(8), heads = new Int32Array(HEAD);
  words.set(entities, 2);
  heads.set([cx, 3, 0, 1, 0, 0, 0, 0, -1, 2, entities.length / 2]);
  return { type: 'meshes', words: words.buffer, heads, count: 1 };
};

beforeEach(() => {
  sent = []; got = [];
  worker = { postMessage: (m) => { sent.push(m); }, onmessage: null };
  link = new WorldLink(worker as unknown as Worker, {
    meshes: () => got.push('meshes'), orders: () => got.push('orders'), links: () => got.push('links'), drop: () => got.push('drop'), box: () => got.push('box'), broken: () => got.push('broken'), refresh: () => got.push('refresh'),
  });
});

describe('the link to the world worker', () => {
  it('keeps what comes before the data, in order, and nothing of a world that is gone by then', () => {
    link.take(world());
    link.take({ type: 'unload', cx: 1, cz: 1 });
    link.reset();
    link.take(world({ minY: 0, height: 256 }));
    link.take({ type: 'chunk', cx: 2, cz: 2, deflated: false, body: new ArrayBuffer(1) });
    link.look({ x: 1, y: 2, z: 3 });
    expect(sent).toEqual([]);
    link.init(data('modern'), new Uint16Array(3));
    expect(types()).toEqual(['init', 'box', 'world', 'chunk']);
    expect(last('world')).toMatchObject({ minY: 0, height: 256, sky: true, view: 6, nether: false, biomes: [{ name: 'minecraft:desert' }] });
    // the version changes: it waits again
    link.hold();
    link.take({ type: 'done' });
    expect(types()).toHaveLength(4);
    link.init(data('modern', '26.3'), new Uint16Array(3));
    expect(types().slice(4)).toEqual(['init', 'box', 'done']);
  });

  it('does not gather a world for as long as the data stays away: it asks for it again once the data is there', () => {
    const waiting = (): number => (link as unknown as { waiting: unknown[] }).waiting.length, block: WorldMessage = { type: 'blocks', list: [1, 2, 3, 4] };
    const column = (bytes: number): WorldMessage => ({ type: 'chunk', cx: 0, cz: 0, deflated: true, body: new ArrayBuffer(bytes) });
    // another world: nothing before it counts
    for (let i = 0; i < 50; i++) { link.take(world()); link.take(block); }
    expect(waiting()).toBe(2);
    for (const [many, m] of [[20_000, block], [70, column(1 << 20)]] as Array<[number, WorldMessage]>) {
      sent.length = got.length = 0;
      link.hold();
      link.take(world());
      let most = 0;
      for (let i = 0; i < many; i++) { link.take(m); most = Math.max(most, waiting()); }
      expect([most <= 10_000, waiting(), got]).toEqual([true, 0, []]);
      link.init(data('modern'), new Uint16Array(3));
      link.take(block); // of the old connection still
      expect([types(), got]).toEqual([['init', 'box'], ['refresh']]);
      // the new one
      link.reset();
      link.take(world());
      link.take(block);
      expect([types().slice(2), got]).toEqual([['reset', 'world', 'blocks'], ['refresh']]);
    }
    // the world came again by itself before the data did: nothing to ask for
    got.length = 0;
    link.hold();
    link.take(world());
    for (let i = 0; i < 20_000; i++) link.take(block);
    link.take(world());
    link.take(block);
    sent.length = 0;
    link.init(data('modern'), new Uint16Array(3));
    expect([types(), got]).toEqual([['init', 'box', 'world', 'blocks'], []]);
  });

  it('asks for light and blocks, and says null for a world that is gone', async () => {
    const at = (): Int32Array => Int32Array.of(1, 2, 3), light = Uint8Array.of(0xf0), states = Uint32Array.of(9);
    expect(await link.ask(at())).toBeNull(); // no worker, no world
    link.init(data('modern'), new Uint16Array(0));
    link.take(world());
    const first = link.ask(at()), second = link.ask(at()), { id, at: places } = last('ask');
    expect([types().at(-1), id, [...places]]).toEqual(['ask', 1, [1, 2, 3]]);
    say({ type: 'answer', id: 0, light, states });
    expect(await first).toEqual({ light, states });
    link.reset();
    worker.onmessage!({ data: { type: 'answer', id: 1, epoch: last('world').epoch, light, states } } as MessageEvent);
    expect(await second).toBeNull();
  });

  it('leaves no question open when the world goes, also when the worker says nothing', async () => {
    const at = (): Int32Array => Int32Array.of(1, 2, 3), answer = (id: number, state: number): object => ({ type: 'answer', id, light: Uint8Array.of(0), states: Uint32Array.of(state) });
    link.take(world());
    expect(await link.ask(at())).toBeNull(); // the data is still loading
    link.init(data('modern'), new Uint16Array(0));
    const a = link.ask(at()), b = link.ask(at()), before = last('world').epoch, { id } = last('ask');
    // each its own, in any order
    say(answer(id, 7));
    say(answer(id - 1, 9));
    expect([(await a)!.states[0], (await b)!.states[0]]).toEqual([9, 7]);
    const silent = link.ask(at()), late = last('ask').id;
    link.take(world());
    expect(await silent).toBeNull();
    const next = link.ask(at());
    say(answer(late, 1), before);
    say(answer(last('ask').id, 2));
    expect((await next)!.states[0]).toBe(2);
  });

  it('drops the answers about an earlier world, but gives their buffers back', () => {
    link.init(data('modern'), new Uint16Array(0));
    link.take(world());
    const before = last('world').epoch;
    say(meshes(0, [5, 77]));
    expect([got, link.entityBlocks.get('0,3,0')]).toEqual([['meshes'], Uint32Array.of(5, 77)]);
    link.reset();
    link.take(world());
    expect([last('world').epoch > before, link.entityBlocks.size, link.info?.minY]).toEqual([true, 0, -64]);
    sent.length = 0;
    worker.onmessage!({ data: { ...meshes(1, []), epoch: before } } as MessageEvent);
    worker.onmessage!({ data: { type: 'links', epoch: before } } as MessageEvent);
    expect([got, types()]).toEqual([['meshes'], ['recycle']]);
  });

  it('keeps what belongs to a column until it goes', () => {
    link.init(data('modern'), new Uint16Array(0));
    link.take(world());
    const version = link.tilesVersion;
    say({ type: 'tiles', cx: 0, cz: 0, tiles: [{ x: 1, y: 2, z: 3, state: 4, data: { kind: 'beacon', levels: 1 } }] });
    say({ type: 'heights', cx: 0, cz: 0, top: new Int16Array(256), biomes: new Uint16Array(256) });
    say(meshes(0, [1, 2]));
    expect([link.tiles.size, link.heights.size, link.entityBlocks.size, link.tilesVersion > version]).toEqual([1, 1, 1, true]);
    say({ type: 'drop', cx: 0, cz: 0 });
    expect([link.tiles.size, link.heights.size, link.entityBlocks.size, got.at(-1)]).toEqual([0, 0, 0, 'drop']);
  });

  it('says where the camera is once per block, and where the box around the bot belongs', () => {
    link.init(data('modern'), new Uint16Array(0));
    link.take(world());
    link.look({ x: 1.2, y: 2.2, z: 3.2 });
    link.look({ x: 1.9, y: 2.9, z: 3.9 });
    expect(types().filter(t => t === 'camera')).toHaveLength(1);
    link.look({ x: 1.9, y: 2.9, z: 3.9 }, { x: 5, y: 6, z: 7 });
    expect(last('camera')).toEqual({ type: 'camera', x: 1.9, y: 2.9, z: 3.9, box: [5, 6, 7] });
  });

  it('knows what a dimension\'s look depends on', () => {
    link.init(data('classic', '1.16.5'), new Uint16Array(0));
    link.take(world({ zoomSeed: '7' }));
    expect(last('world')).toMatchObject({ nether: false, zoomFlat: true, zoomSeed: '7' });
    link.take(world({ type: 'minecraft:the_nether', hasSkyLight: false }));
    expect(last('world')).toMatchObject({ nether: true, sky: false });
    expect(last('world').zoomFlat).toBeUndefined();
    // a server's own type says it itself
    link.take(world({ type: 'my:cave', typeData: { effects: 'minecraft:the_nether' } }));
    expect(last('world').nether).toBe(true);
    link.take(world({ type: 'minecraft:the_nether', typeData: { cardinal_light: 'default' } }));
    expect(last('world').nether).toBe(false);
    // nobody named the biomes: plains, not the white of an unknown one
    link.take(world({ biomes: [] }));
    expect(last('world').biomes).toEqual([{ name: 'plains' }]);
  });
});

describe('a recording of wire revision 1', () => {
  const section = (state: number): Uint8Array => { const b = new Uint8Array(12288); for (let i = 0; i < 4096; i++) b[i * 2] = i === 300 ? 33 : state & 255; return b; };
  const body = (sky: boolean, deflated: boolean): ArrayBuffer => {
    const sections = new Array<Uint8Array | null>(16).fill(null);
    sections[2] = section(16);
    const raw = encodeColumn(sections, new Uint8Array(256).fill(4), sky, [{ x: 3, y: 40, z: 5, lines: ['a', '', '', 'd'] }], [
      { x: 1, y: 41, z: 2, kind: 'skull', skull: 3, rot: 7, skin: 'skins/x.png' }, { x: 1, y: 42, z: 2, kind: 'banner', base: 1, patterns: [['bs', 15], ['??', 1]] }, { x: 1, y: 43, z: 2, kind: 'pot', contents: 'rose' },
    ]);
    return new Uint8Array(deflated ? zlib.deflateRawSync(raw) : raw).buffer;
  };
  let out: WorldMessage[], old: Revision1;
  beforeEach(() => { out = []; old = new Revision1((m) => { out.push(m); }); });

  it('becomes a world of 256 rows, in the order the messages came', async () => {
    void old.take({ type: 'chunk', cx: -1, cz: 2, deflated: true, body: body(true, true) }, 8);
    void old.take({ type: 'chunk', cx: 0, cz: 2, deflated: false, body: body(true, false) }, 8);
    await old.take({ type: 'blocks', list: [-1, 40, 33, 0] }, 8);
    expect(out.map(m => m.type)).toEqual(['world', 'column', 'column', 'blocks']);
    expect(out[0]).toMatchObject({ view: 8, info: { minY: 0, height: 256, hasSkyLight: true, type: 'minecraft:overworld' } });
    const { column } = out[1] as Extract<WorldMessage, { type: 'column' }>, s = column.sections[2]!;
    expect([column.sections.filter(Boolean).length, s.palette[s.cells![0]], s.palette[s.cells![300]], column.biomes]).toEqual([1, 16, 33, { kind: 'column', ids: new Uint8Array(256).fill(4) }]);
    expect(column.tiles).toEqual([
      { x: -13, y: 40, z: 37, data: { kind: 'sign', front: { lines: ['a', '', '', 'd'] } } },
      { x: -15, y: 41, z: 34, data: { kind: 'head', type: 'player', rot: 7, skin: 'skins/x.png' } },
      { x: -15, y: 42, z: 34, data: { kind: 'banner', base: 'red', patterns: [['stripe_bottom', 'white']] } },
      { x: -15, y: 43, z: 34, data: { kind: 'pot', contents: 'rose' } },
    ]);
  });

  it('survives a broken column, and does not inflate one after the other', async () => {
    let running = 0, most = 0;
    const Real = globalThis.DecompressionStream;
    globalThis.DecompressionStream = class extends Real {
      constructor(f: CompressionFormat) { super(f); most = Math.max(most, ++running); setTimeout(() => { running--; }, 5); }
    };
    try {
      const all = Array.from({ length: 20 }, (_, cx) => old.take({ type: 'chunk', cx, cz: 0, deflated: true, body: cx === 3 ? new Uint8Array([1, 2, 3]).buffer : body(true, true) }, 8));
      await Promise.all(all);
    } finally { globalThis.DecompressionStream = Real; }
    expect(most).toBe(20);
    expect(out.flatMap(m => (m.type === 'column' ? [m.column.cx] : []))).toEqual(Array.from({ length: 20 }, (_, i) => i).filter(i => i !== 3));
  });

  it('that goes to another world loses what was still under way, and its first column says if there is a sky', async () => {
    const late = old.take({ type: 'chunk', cx: 0, cz: 0, deflated: true, body: body(true, true) }, 8);
    old.reset();
    await late;
    expect(out).toEqual([]);
    await old.take({ type: 'chunk', cx: 0, cz: 0, deflated: true, body: body(false, true) }, 8);
    expect(out[0]).toMatchObject({ type: 'world', info: { hasSkyLight: false, type: 'minecraft:the_nether' } });
  });
});
