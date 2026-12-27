/// <reference lib="dom" />
/**
 * The whole page (app.ts) against a scripted server: a stand-in browser without pixels (every WebGL and canvas call
 * succeeds and does nothing), a small data set, a socket and a worker the test holds.
 */
import { afterAll, beforeAll, describe, expect, it, vi } from 'vitest';
import { STATES_LAYOUT, type AssetManifest, type StateTable } from '../src/shared/data.js';
import { S, Writer, encodeColumn } from '../src/shared/protocol.js';
import { S2 } from '../src/shared/protocol2.js';
import { HEAD } from '../src/world/schedule.js';
import { OPAQUE, build, cube } from './world/fixture.js';

/** Takes every property, call and assignment; a number where one is needed. */
function anything(own: Record<string, unknown> = {}): any {
  const target = Object.assign(() => undefined, own) as unknown as Record<PropertyKey, unknown>;
  const self: any = new Proxy(target, {
    get: (t, k) => {
      if (k === Symbol.toPrimitive) return () => 1;
      if (k === Symbol.iterator) return function* () { /* empty */ };
      if (k === 'then') return undefined;
      return Object.hasOwn(own, k) || Object.hasOwn(t, k) && k !== 'prototype' && k !== 'length' && k !== 'name' ? t[k] : self;
    },
    set: (t, k, v) => { t[k] = v; return true; },
    apply: () => self,
  });
  return self;
}

class Socket {
  static last: Socket;
  readyState = 1;
  onopen?: () => void;
  onmessage?: (e: { data: ArrayBuffer }) => void;
  onclose?: (e: { reason: string }) => void;
  constructor(readonly url: string) { Socket.last = this; }
  send(): void { /* pings and ACKs */ }
  close(): void { /* not used */ }
  open(): void { this.onopen!(); }
  drop(): void { this.readyState = 3; this.onclose!({ reason: '' }); }
  frame(...messages: Uint8Array[]): void {
    const all = Buffer.concat(messages);
    this.onmessage!({ data: all.buffer.slice(all.byteOffset, all.byteOffset + all.length) as ArrayBuffer });
  }
}

type Sent = { type: string; epoch?: number; cx?: number; id?: string; column?: { cx: number } } & Record<string, unknown>;
const toWorker: Sent[] = [];
class WorkerStub {
  static last: WorkerStub;
  onmessage?: (e: { data: unknown }) => void;
  constructor() { WorkerStub.last = this; }
  postMessage(m: Sent): void { toWorker.push(m); }
}
const last = (type: string): Sent => toWorker.filter(m => m.type === type).at(-1)!;
const epoch = (): number => last('world').epoch!;
/** What the worker posts to the page. */
const say = (m: { type: string } & Record<string, unknown>): void => { WorkerStub.last.onmessage!({ data: { epoch: epoch(), ...m } }); };

function message(type: number, f: (w: Writer) => void = () => undefined): Uint8Array {
  const w = new Writer();
  const at = w.begin(type);
  f(w);
  w.end(at);
  return w.done();
}
const json = (type: number, v: unknown) => message(type, w => { w.bytes(new TextEncoder().encode(JSON.stringify(v))); });
const NOW = { game: '26.4.1', assets: { id: '26.4.1', manifest: 'v2/26.4.1.json' } };
const hello = () => json(S.HELLO, { protocol: 2, account: 'Bot', viewDistance: 8, ...NOW });
const inGame = (status = '') => json(S.STATE, { inGame: true, status, account: 'Bot', ...NOW });
const world = () => json(S2.WORLD, { dimension: 'minecraft:overworld', type: 'minecraft:overworld', minY: -64, height: 384, hasSkyLight: true, hasCeiling: false, ambientLight: 0, seaLevel: 63, biomes: [{ name: 'minecraft:plains' }] });
const spawn = (id: number) => message(S2.SPAWN2, (w) => {
  w.u32(id).u8(3).str('minecraft:zombie').bytes(new Uint8Array(16)).f64(1).f64(64).f64(1).f32(0).f32(0).f32(0).f32(0.6).f32(1.95).i32(0);
});
const chunk = (cx: number) => message(S2.COLUMN, (w) => { w.i32(cx).i32(0).u8(0); });
const pose = (x: number, y: number, z: number) => message(S.POSE, (w) => { w.f64(Date.now()).u32(1).f64(x).f64(y).f64(z).f32(0).f32(0).u8(1).f32(0).f32(0).f32(0); });

const entities = (): number[] => (window as any).__viewerEntities().map((e: { id: number }) => e.id);
/** The columns the worker holds after what the page posted. */
function columns(): number[] {
  const held = new Set<number>();
  for (const m of toWorker) {
    if (m.type === 'reset' || m.type === 'world') held.clear();
    else if (m.type === 'chunk') held.add(m.cx!);
    else if (m.type === 'column') held.add(m.column!.cx);
    else if (m.type === 'unload') held.delete(m.cx!);
  }
  return [...held];
}

const elements = new Map<string, any>();
const text = (id: string): string => elements.get(id).textContent;
/** The page's next picture, as the browser would call for it. */
let nextFrame: (now: number) => void = () => undefined;
const picture = (): void => { vi.advanceTimersByTime(16); nextFrame(performance.now()); };
/** Everything the page complained about. */
const complaints: unknown[][] = [];

function stateFile(t: StateTable): ArrayBuffer {
  const { magic, format, header, u16, u8, u16More } = STATES_LAYOUT, file = new ArrayBuffer(header + t.count * (u16.length * 2 + u8.length + u16More.length * 2));
  new Uint32Array(file, 0, 4).set([magic, format, t.count, 0]);
  let at: number = header;
  const table = t as unknown as Record<string, ArrayLike<number>>;
  for (const k of u16) { new Uint16Array(file, at, t.count).set(table[k]); at += t.count * 2; }
  for (const k of u8) { new Uint8Array(file, at, t.count).set(table[k]); at += t.count; }
  for (const k of u16More) { new Uint16Array(file, at, t.count).set(table[k]); at += t.count * 2; }
  return file;
}

beforeAll(async () => {
  vi.useFakeTimers();
  for (const how of ['error', 'warn'] as const) vi.spyOn(console, how).mockImplementation((...a) => { complaints.push(a); });
  const element = () => anything({ textContent: '', hidden: false, clientWidth: 100, clientHeight: 100, width: 100, height: 100, style: {}, dataset: {} });
  // air and stone, one texture of 2 x 2 texels with its small copy
  const { data, table } = build([cube(0)], [{ model: 0 }], { air: { flags: 1 }, stone: { ...OPAQUE, visuals: [[0]] } });
  data.textures = [{ name: 'block/stone', size: 2, at: 0 }];
  data.fluids = { water: { still: 0, flow: 0 }, lava: { still: 0, flow: 0 } };
  const manifest = (id: string, family: AssetManifest['family']) => ({ format: 1, id, family, files: { blocks: 'blocks.json', states: 'states.bin', blockPack: 'pack.bin', biomes: 'biomes.json', colormaps: 'maps.bin' } });
  const files: Record<string, unknown> = {
    '26.4.1.json': manifest('26.4.1', 'modern'), '1.8.9.json': manifest('1.8.9', 'legacy'), 'blocks.json': data, 'states.bin': stateFile(table), 'pack.bin': new ArrayBuffer(20),
    'biomes.json': { biomes: [{ name: 'plains', id: 0, temperature: 0.8, downfall: 0.4, water: 0x3f76e4 }] }, 'maps.bin': new ArrayBuffer(3 * 256 * 256 * 3),
  };
  const globals: Record<string, unknown> = {
    __VIEWER: { worker: 'worker.js' },
    location: { search: '', protocol: 'http:', host: '127.0.0.1', pathname: '/' },
    document: {
      getElementById: (id: string) => { if (!elements.has(id)) elements.set(id, element()); return elements.get(id); },
      createElement: element, querySelectorAll: () => [], body: element(), addEventListener: () => undefined,
    },
    localStorage: { getItem: () => null, setItem: () => undefined },
    matchMedia: () => ({ matches: false }),
    addEventListener: () => undefined,
    requestAnimationFrame: (f: (now: number) => void) => { nextFrame = f; return 0; },
    fetch: async (url: string) => { const f = files[url.replace('v2/', '')]; return { ok: f !== undefined, status: f === undefined ? 404 : 200, json: async () => f, arrayBuffer: async () => f }; },
    WebSocket: Socket,
    ResizeObserver: class { observe(): void { /* the page is never resized */ } },
    getComputedStyle: () => ({ paddingBottom: '0px' }),
    Worker: WorkerStub,
  };
  for (const [k, v] of Object.entries(globals)) vi.stubGlobal(k, v);
  vi.stubGlobal('window', globalThis);
  await import('../src/app.js');
  await vi.waitFor(() => expect(Socket.last).toBeDefined());
});
afterAll(() => { vi.restoreAllMocks(); });

describe('page: a new connection', () => {
  it('starts from an empty world, whatever the old one left', async () => {
    const first = Socket.last;
    expect(first.url).toBe('ws://127.0.0.1/ws?mode=fp&proto=2');
    first.open();
    first.frame(hello(), inGame(), world(), spawn(7), spawn(8));
    first.frame(chunk(1));
    first.frame(chunk(2));
    expect([entities(), toWorker]).toEqual([[7, 8], []]);
    // the data of the version is there: what has waited for it goes out, in order
    await vi.waitFor(() => expect(last('init')?.id).toBe('26.4.1'));
    expect(toWorker.map(m => m.type).filter(t => t !== 'want')).toEqual(['init', 'box', 'world', 'chunk', 'chunk']);
    expect(columns()).toEqual([1, 2]);

    // while the page is away, entity 7 leaves and column 1 goes out of range; the new stream never knew them
    first.drop();
    vi.advanceTimersByTime(500);
    const second = Socket.last;
    expect(second).not.toBe(first);
    second.open();
    second.frame(hello(), inGame(), world(), spawn(8));
    second.frame(chunk(2));
    expect([entities(), columns()]).toEqual([[8], [2]]);
    expect(toWorker.filter(m => m.type === 'init')).toHaveLength(1); // the same version
  });
});

describe('page: the worker', () => {
  const signs = (): number => (window as any).__viewerStats().signs;
  const sign = (cx: number) => ({ type: 'tiles', cx, cz: 0, tiles: [{ x: cx * 16, y: 64, z: 0, state: 1, data: { kind: 'sign', front: { lines: ['a', '', '', ''] } } }] });

  it('what it still had under way for the old world is dropped after a reset', () => {
    say(sign(1));
    expect(signs()).toBe(1);
    const before = epoch();
    Socket.last.frame(message(S.RESET));
    expect(signs()).toBe(0);
    say({ ...sign(2), epoch: before }); // decoded before the worker saw the reset
    expect(signs()).toBe(0);
    Socket.last.frame(world());
    say({ ...sign(2), epoch: before });
    expect(signs()).toBe(0);
    say(sign(3));
    expect(signs()).toBe(1);
  });
});

describe('page: a picture', () => {
  it('is taken through the bot\'s eyes, or from where a tool puts the camera', () => {
    Socket.last.frame(inGame('mining'), spawn(7), pose(100.5, 50, -20.5));
    picture();
    expect([text('info'), text('status'), text('coords'), text('state')]).toEqual(['Bot · 26.4.1', 'mining', 'XYZ 100.5 50.0 -20.5', 'Loading the world…']);
    expect(last('camera')).toMatchObject({ x: 100.5, y: 50 + 1.62, z: -20.5 });
    window.__viewerCam!(10, -50, 20, 1, 0.5);
    picture();
    expect(last('camera')).toMatchObject({ x: 10, y: -50, z: 20 });
    expect(window.__viewerStats!()).toMatchObject({ mode: 'free', inGame: true, entities: 1, width: 100, sections: 0 });
  });

  it('has the first meshes, and then nothing stands over it', () => {
    const heads = new Int32Array(HEAD), words = new Uint32Array(16);
    heads.set([0, 1, 1, 1, 0, 1, 0, 0, -1, 0, 0]);
    say({ type: 'links', cx: 0, cz: 1, links: new Uint16Array(24).fill(0xffff), drawn: new Uint8Array(24).fill(1) });
    say({ type: 'meshes', words: words.buffer, heads, count: 1 });
    picture();
    expect([text('state'), window.__viewerStats!().sections]).toEqual(['', 1]);
    expect(last('recycle')).toMatchObject({ words: words.buffer }); // the worker gets its buffer back
    Socket.last.frame(json(S.STATE, { inGame: false, message: 'Waiting' }));
    picture();
    expect(text('state')).toBe('Waiting');
  });
});

describe('page: a recording of wire revision 1', () => {
  it('is drawn with the blocks of 1.8.9, in the heights of its world', async () => {
    const game = { game: '26.4.1', drawnWith: '1.8.9', worldMinY: -64 };
    toWorker.length = 0;
    Socket.last.frame(json(S.HELLO, { account: 'Bot', viewDistance: 8, ...game }), json(S.STATE, { inGame: true, status: '', ...game }), pose(100.5, 114, -20.5), message(S.SPAWN, (w) => {
      w.u32(9).u8(3).str('Zombie').str('').f64(1).f64(64).f64(1).f32(0).f32(0).f32(0).f32(0.6).f32(1.95).u16(0).u16(0).u16(0);
    }));
    const section = new Uint8Array(12288).map((_, i) => (i < 8192 && !(i & 1) ? 16 : 0)), body = encodeColumn([section], new Uint8Array(256), true);
    Socket.last.frame(message(S.CHUNK, (w) => { w.i32(4).i32(0).u8(0).bytes(body); }));
    await vi.waitFor(() => expect(last('column')).toBeDefined());
    expect(last('init').id).toBe('1.8.9');
    expect(last('world')).toMatchObject({ minY: 0, height: 256, sky: true });
    expect([columns(), entities()]).toEqual([[4], [9]]);
    window.__viewerCam!(10, -50, 20, 1, 0.5);
    picture();
    expect([text('info'), text('coords')]).toEqual(['Bot · 26.4.1 (drawn with 1.8.9 assets)', 'XYZ 100.5 50.0 -20.5']);
    expect(last('camera')).toMatchObject({ x: 10, y: 14, z: 20 }); // world −50 is row 14
  });

  it('and nothing of all this made the page complain', () => { expect(complaints).toEqual([]); });
});
