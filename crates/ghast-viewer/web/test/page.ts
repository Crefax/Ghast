/// <reference lib="dom" />
/**
 * The whole page (app.ts) in a stand-in browser without pixels: every WebGL and canvas call succeeds and does nothing,
 * there is a small data set, and the test holds the socket, the worker and the clock. One page per test file.
 */
import { expect, vi } from 'vitest';
import { STATES_LAYOUT, type AssetManifest, type StateTable } from '../src/shared/data.js';
import { C, S, Writer } from '../src/shared/protocol.js';
import { S2 } from '../src/shared/protocol2.js';
import { OPAQUE, build, cube } from './world/fixture.js';

/** Takes every property, call and assignment; a number where one is needed. */
export function anything(own: Record<string, unknown> = {}): any {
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

export class Socket {
  static last: Socket;
  readyState = 1;
  onopen?: () => void;
  onmessage?: (e: { data: ArrayBuffer }) => void;
  onclose?: (e: { reason: string }) => void;
  /** What the page sent: pings, ACKs, wishes about a recording. */
  readonly sent: DataView[] = [];
  constructor(readonly url: string) { Socket.last = this; }
  /** (a server that says nothing to a ping is given up: net.ts) */
  send(b: ArrayBuffer): void {
    const v = new DataView(b);
    this.sent.push(v);
    if (v.getUint8(0) === C.PING) setTimeout(() => { if (this.readyState === 1) this.frame(message(S.PONG, (w) => { w.f64(v.getFloat64(1, true)).f64(Date.now()); })); }, 1);
  }
  close(): void { /* not used */ }
  open(): void { this.onopen!(); }
  drop(): void { this.readyState = 3; this.onclose!({ reason: '' }); }
  frame(...messages: Uint8Array[]): void {
    const all = Buffer.concat(messages);
    this.onmessage!({ data: all.buffer.slice(all.byteOffset, all.byteOffset + all.length) as ArrayBuffer });
  }
}

export type Sent = { type: string; epoch?: number; cx?: number; id?: string; column?: { cx: number } } & Record<string, unknown>;
export const toWorker: Sent[] = [];
class WorkerStub {
  static last: WorkerStub;
  onmessage?: (e: { data: unknown }) => void;
  constructor() { WorkerStub.last = this; }
  postMessage(m: Sent): void { toWorker.push(m); }
}
export const last = (type: string): Sent => toWorker.filter(m => m.type === type).at(-1)!;
export const epoch = (): number => last('world').epoch!;
/** What the worker posts to the page. */
export const say = (m: { type: string } & Record<string, unknown>): void => { WorkerStub.last.onmessage!({ data: { epoch: epoch(), ...m } }); };

// ---- the server's messages

export function message(type: number, f: (w: Writer) => void = () => undefined): Uint8Array {
  const w = new Writer();
  const at = w.begin(type);
  f(w);
  w.end(at);
  return w.done();
}
export const json = (type: number, v: unknown) => message(type, w => { w.bytes(new TextEncoder().encode(JSON.stringify(v))); });
const NOW = { game: '26.4.1', assets: { id: '26.4.1', manifest: 'v2/26.4.1.json' } };
export const hello = (more = {}) => json(S.HELLO, { protocol: 2, account: 'Bot', viewDistance: 8, ...NOW, ...more });
export const inGame = (status = '') => json(S.STATE, { inGame: true, status, account: 'Bot', ...NOW });
export const world = () => json(S2.WORLD, { dimension: 'minecraft:overworld', type: 'minecraft:overworld', minY: -64, height: 384, hasSkyLight: true, hasCeiling: false, ambientLight: 0, seaLevel: 63, biomes: [{ name: 'minecraft:plains' }] });
export const spawn = (id: number) => message(S2.SPAWN2, (w) => {
  w.u32(id).u8(3).str('minecraft:zombie').bytes(new Uint8Array(16)).f64(1).f64(64).f64(1).f32(0).f32(0).f32(0).f32(0.6).f32(1.95).i32(0);
});
export const pose = (x: number, y: number, z: number, tick = 1, ago = 0) => message(S.POSE, (w) => { w.f64(Date.now() - ago).u32(tick).f64(x).f64(y).f64(z).f32(0).f32(0).u8(1).f32(0).f32(0).f32(0); });

// ---- the browser

export const elements = new Map<string, any>();
export const text = (id: string): string => elements.get(id).textContent;
/** The page's next picture, as the browser would call for it. */
let nextFrame: (now: number) => void = () => undefined;
export const picture = (): void => { vi.advanceTimersByTime(16); nextFrame(performance.now()); };
/** Everything the page complained about. */
export const complaints: unknown[][] = [];
/** What the page listens to on its canvas and its document, by the event. */
export const listeners = new Map<string, (e: unknown) => void>();
/** What is served below `v2/`, and what was asked for. */
export const files: Record<string, unknown> = {};
export const asked: string[] = [];
/** Files that do not come. */
export const missing = new Set<string>();
export const page = { hidden: false, loads: 0, url: '' };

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

/** Loads the page with these URL parameters; `more`: files of 26.4.1 beyond those of its blocks. */
export async function open(search = '', more: AssetManifest['files'] | object = {}): Promise<void> {
  vi.useFakeTimers();
  for (const how of ['error', 'warn'] as const) vi.spyOn(console, how).mockImplementation((...a) => { complaints.push(a); });
  const element = (own: object = {}) => anything({ textContent: '', hidden: false, clientWidth: 100, clientHeight: 100, width: 100, height: 100, style: {}, dataset: {}, ...own });
  const listen = { addEventListener: (type: string, f: (e: unknown) => void) => { listeners.set(type, f); } };
  // air and stone, one texture of 2 x 2 texels with its small copy
  const { data, table } = build([cube(0)], [{ model: 0 }], { air: { flags: 1 }, stone: { ...OPAQUE, visuals: [[0]] } });
  data.textures = [{ name: 'block/stone', size: 2, at: 0 }];
  data.fluids = { water: { still: 0, flow: 0 }, lava: { still: 0, flow: 0 } };
  const manifest = (id: string, family: AssetManifest['family'], others = {}) => ({ format: 1, id, family, files: { blocks: 'blocks.json', states: 'states.bin', blockPack: 'pack.bin', biomes: 'biomes.json', colormaps: 'maps.bin', ...others } });
  Object.assign(files, {
    '26.4.1.json': manifest('26.4.1', 'modern', more), '1.8.9.json': manifest('1.8.9', 'legacy'), 'blocks.json': data, 'states.bin': stateFile(table), 'pack.bin': new ArrayBuffer(20),
    'biomes.json': { biomes: [{ name: 'plains', id: 0, temperature: 0.8, downfall: 0.4, water: 0x3f76e4 }] }, 'maps.bin': new ArrayBuffer(3 * 256 * 256 * 3),
  });
  const get = (url: string): unknown => { const name = url.replace('v2/', ''); asked.push(name); if (missing.has(name)) throw new TypeError('Failed to fetch'); return files[name]; };
  const globals: Record<string, unknown> = {
    __VIEWER: { worker: 'worker.js', build: 'a1' },
    location: { search, protocol: 'http:', host: '127.0.0.1', pathname: '/', reload: () => { page.loads++; } },
    history: { replaceState: (_s: unknown, _t: string, url: string) => { page.url = url; } },
    document: {
      getElementById: (id: string) => { if (!elements.has(id)) elements.set(id, element(id === 'view' ? listen : {})); return elements.get(id); },
      createElement: () => element(), querySelectorAll: () => [], body: element(), ...listen, get hidden() { return page.hidden; },
    },
    localStorage: { getItem: () => null, setItem: () => undefined },
    sessionStorage: (() => { const kept = new Map<string, string>(); return { getItem: (k: string) => kept.get(k) ?? null, setItem: (k: string, v: string) => { kept.set(k, v); } }; })(),
    matchMedia: () => ({ matches: false }),
    addEventListener: () => undefined,
    requestAnimationFrame: (f: (now: number) => void) => { nextFrame = f; return 0; },
    fetch: async (url: string) => { const f = get(url); return { ok: f !== undefined, status: f === undefined ? 404 : 200, json: async () => f, arrayBuffer: async () => f, blob: async () => f }; },
    createImageBitmap: async () => ({ width: 1, height: 1 }),
    ImageData: class { constructor(readonly data: Uint8ClampedArray, readonly width: number, readonly height: number) {} },
    WebSocket: Socket,
    ResizeObserver: class { observe(): void { /* the page is never resized */ } },
    getComputedStyle: () => ({ paddingBottom: '0px' }),
    Worker: WorkerStub,
  };
  for (const [k, v] of Object.entries(globals)) vi.stubGlobal(k, v);
  vi.stubGlobal('window', globalThis);
  await import('../src/app.js');
  await vi.waitFor(() => expect(Socket.last).toBeDefined());
}
