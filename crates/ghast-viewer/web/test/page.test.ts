/// <reference lib="dom" />
/**
 * The whole page (main.ts) against a scripted server: a stand-in browser without pixels (every WebGL and
 * canvas call succeeds and does nothing), a socket and a worker the test holds.
 */
import { beforeAll, describe, expect, it, vi } from 'vitest';
import { S, Writer } from '../src/shared/protocol.js';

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
  constructor() { Socket.last = this; }
  send(): void { /* pings and ACKs */ }
  close(): void { /* not used */ }
  open(): void { this.onopen!(); }
  drop(): void { this.readyState = 3; this.onclose!({ reason: '' }); }
  frame(...messages: Uint8Array[]): void {
    const all = Buffer.concat(messages);
    this.onmessage!({ data: all.buffer.slice(all.byteOffset, all.byteOffset + all.length) as ArrayBuffer });
  }
}

const toWorker: Array<{ type: string; cx?: number }> = [];

function message(type: number, f: (w: Writer) => void = () => undefined): Uint8Array {
  const w = new Writer();
  const at = w.begin(type);
  f(w);
  w.end(at);
  return w.done();
}
const json = (type: number, v: unknown) => message(type, w => { w.bytes(new TextEncoder().encode(JSON.stringify(v))); });
const hello = () => json(S.HELLO, { protocol: 1, version: '1.8.8', account: 'Bot', mode: 'fp', viewDistance: 8, now: Date.now() });
const inGame = () => json(S.STATE, { inGame: true, message: '', status: '', account: 'Bot' });
const spawn = (id: number) => message(S.SPAWN, (w) => {
  w.u32(id).u8(3).str('Zombie').str('');
  w.f64(1).f64(64).f64(1).f32(0).f32(0).f32(0).f32(0.6).f32(1.95).u16(0).u16(0).u16(0);
});
const chunk = (cx: number) => message(S.CHUNK, (w) => { w.i32(cx).i32(0).u8(0); });

const entities = (): number[] => (window as any).__viewerEntities().map((e: { id: number }) => e.id);
/** The columns the mesher worker holds after what the page posted. */
function columns(): number[] {
  const held = new Set<number>();
  for (const m of toWorker) {
    if (m.type === 'reset') held.clear();
    else if (m.type === 'chunk') held.add(m.cx!);
    else if (m.type === 'unload') held.delete(m.cx!);
  }
  return [...held];
}

beforeAll(async () => {
  vi.useFakeTimers();
  const element = () => anything({ textContent: '', hidden: false, clientWidth: 100, clientHeight: 100, width: 100, height: 100, style: {}, dataset: {} });
  const elements = new Map<string, any>();
  const data = { layers: [], models: [], blocks: [], items: {}, biomes: [], images: [] };
  const header = new TextEncoder().encode(JSON.stringify({ layers: [], images: {} }));
  const pack = new Uint8Array(4 + header.length);
  new DataView(pack.buffer).setUint32(0, header.length, true);
  pack.set(header, 4);
  const globals: Record<string, unknown> = {
    __VIEWER: { data: 'data.json', pack: 'pack.bin', worker: 'worker.js' },
    location: { search: '', protocol: 'http:', host: '127.0.0.1', pathname: '/' },
    document: {
      getElementById: (id: string) => { if (!elements.has(id)) elements.set(id, element()); return elements.get(id); },
      createElement: element, querySelectorAll: () => [], body: element(), addEventListener: () => undefined,
    },
    localStorage: { getItem: () => null, setItem: () => undefined },
    matchMedia: () => ({ matches: false }),
    addEventListener: () => undefined,
    requestAnimationFrame: () => 0,
    fetch: async (url: string) => (url === 'data.json' ? { json: async () => data } : { ok: true, arrayBuffer: async () => pack.buffer }),
    WebSocket: Socket,
    Worker: class { postMessage(m: { type: string }): void { toWorker.push(m); } },
  };
  for (const [k, v] of Object.entries(globals)) vi.stubGlobal(k, v);
  vi.stubGlobal('window', globalThis);
  await import('../src/main.js');
  await vi.waitFor(() => expect(Socket.last).toBeDefined());
});

describe('page: a new connection', () => {
  it('starts from an empty world, whatever the old one left', () => {
    const first = Socket.last;
    first.open();
    first.frame(hello(), inGame(), spawn(7), spawn(8));
    first.frame(chunk(1));
    first.frame(chunk(2));
    expect(entities()).toEqual([7, 8]);
    expect(columns()).toEqual([1, 2]);

    // while the page is away, entity 7 leaves and column 1 goes out of range; the new stream never knew them
    first.drop();
    vi.advanceTimersByTime(500);
    const second = Socket.last;
    expect(second).not.toBe(first);
    second.open();
    second.frame(hello(), inGame(), spawn(8));
    second.frame(chunk(2));
    expect(entities()).toEqual([8]);
    expect(columns()).toEqual([2]);
  });
});
