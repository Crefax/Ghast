/** The page's socket (net.ts): the server's clock, sockets that die, a page that comes back from the background, handlers that throw. */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { Net, clientNow } from '../src/net.js';
import { C, S, Writer } from '../src/shared/protocol.js';
import { S2 } from '../src/shared/protocol2.js';

/** How far the server's clock is before the page's, ms; how long the n-th ping takes there and back, null: no answer ever. */
let ahead: number, trip: (n: number) => [number, number] | null;
/** Sockets open after this time; null: never. */
let opens: number | null;
let answers: number, sockets: Socket[], net: Net, states: boolean[], onMessage: (type: number) => void;

function frame(...messages: Array<[type: number, f?: (w: Writer) => void]>): ArrayBuffer {
  const w = new Writer();
  for (const [type, f] of messages) { const at = w.begin(type); f?.(w); w.end(at); }
  return w.done().slice().buffer as ArrayBuffer;
}

class Socket {
  readyState = 0;
  binaryType = '';
  acks: number[] = [];
  onopen?: () => void;
  onmessage?: (e: { data: ArrayBuffer }) => void;
  onclose?: (e: { reason: string }) => void;
  constructor() { sockets.push(this); if (opens !== null) setTimeout(() => this.open(), opens); }
  open(): void { this.readyState = 1; this.onopen!(); }
  /** (A browser says so later, if the other side is gone much later.) */
  close(): void { this.readyState = 2; }
  drop(): void { this.readyState = 3; this.onclose!({ reason: '' }); }
  send(b: ArrayBuffer): void {
    const v = new DataView(b), value = v.getFloat64(1, true);
    if (v.getUint8(0) === C.ACK) this.acks.push(value);
    const t = v.getUint8(0) === C.PING ? trip(answers++) : null;
    if (t) setTimeout(() => { const f = frame([S.PONG, w => w.f64(value).f64(clientNow() + ahead)]); setTimeout(() => this.onmessage!({ data: f }), t[1]); }, t[0]);
  }
}

const page = {
  hidden: false,
  listeners: new Map<string, () => void>(),
  on(event: string, f: () => void): void { page.listeners.set(event, f); },
  say(event: string): void { page.listeners.get(event)!(); },
  hide(hidden: boolean): void { page.hidden = hidden; page.say('visibilitychange'); },
};
const wait = (ms: number): void => { vi.advanceTimersByTime(ms); };
const last = (): Socket => sockets.at(-1)!;

beforeEach(() => {
  vi.useFakeTimers();
  ahead = 5000; answers = 0; opens = 0; trip = () => [2, 2];
  sockets = []; states = []; page.hidden = false; onMessage = () => undefined;
  vi.stubGlobal('window', globalThis);
  vi.stubGlobal('WebSocket', Socket);
  net = new Net('ws://x', (type) => onMessage(type), (ok) => { states.push(ok); }, page);
  net.connect();
});
afterEach(() => { vi.unstubAllGlobals(); vi.restoreAllMocks(); vi.useRealTimers(); });

describe('the server\'s clock', () => {
  const wrong = (): number => Math.abs(net.serverNow() - (clientNow() + ahead));

  it('is not led away by a slope of a few seconds while nothing comes', () => {
    // three answers, each a little more lopsided than the one before: that looks like a clock that runs
    trip = (n) => [2 + n, 4 - n];
    wait(2500);
    expect(wrong()).toBeLessThan(3);
    page.hide(true);
    trip = () => null;
    wait(600_000);
    expect(wrong()).toBeLessThan(10);
  });

  it('follows clocks that drift apart', () => {
    for (let i = 0; i < 100; i++) { wait(200); ahead += 0.1; }
    expect(wrong()).toBeLessThan(0.5);
  });

  it('is right one round trip after the page is back, also when a clock stood still meanwhile', () => {
    wait(12_000);
    expect(wrong()).toBeLessThan(1);
    page.hide(true);
    ahead += 600_000; // the computer slept: the page's clock did not run
    page.hide(false);
    wait(5);
    expect(wrong()).toBeLessThan(1);
  });

  it('does not take a slow answer for another clock', () => {
    wait(12_000);
    trip = () => [300, 0];
    wait(1500);
    expect(wrong()).toBeLessThan(1);
  });
});

describe('a socket', () => {
  it('that says nothing any more is given up, and nothing it does later touches the next one', () => {
    wait(3000);
    trip = () => null;
    wait(4500);
    expect([sockets.length, net.connected]).toEqual([1, true]);
    wait(1500);
    expect([net.connected, sockets[0].readyState]).toEqual([false, 2]);
    trip = () => [2, 2];
    wait(600);
    expect([sockets.length, net.connected, states]).toEqual([2, true, [true, false, true]]);
    const got: number[] = [], pings = answers;
    onMessage = (type) => got.push(type);
    sockets[0].onmessage!({ data: frame([S.RESET], [S2.COLUMN]) });
    sockets[0].drop();
    sockets[0].onopen!();
    wait(3000);
    expect([got, sockets.length, net.connected, states.length, last().acks]).toEqual([[], 2, true, 3, []]);
    expect(answers - pings).toBeGreaterThanOrEqual(3); // it is still asked
  });

  it('that is only slow stays: whatever comes is a sign of life', () => {
    trip = () => null;
    for (let i = 0; i < 15; i++) { wait(4000); last().onmessage!({ data: frame([S.POSE]) }); }
    expect(sockets).toHaveLength(1);
    trip = () => [4000, 500];
    wait(60_000);
    expect([sockets.length, states]).toEqual([1, [true]]);
  });

  /** A slow link: every new socket says HELLO, then nothing for `quiet` ms (one large frame is on its way), then all is well. */
  const slowly = (quiet: number, ms: number): void => {
    trip = () => null;
    let socket: Socket | null = null, openedAt = 0;
    for (let t = 0; t < ms; t += 100) {
      wait(100);
      if (last() !== socket && last().readyState === 1) { socket = last(); openedAt = t; trip = () => null; socket.onmessage!({ data: frame([S.HELLO]) }); }
      if (socket?.readyState === 1 && t === openedAt + quiet) { socket.onmessage!({ data: frame([S2.COLUMN]) }); trip = () => [2, 2]; }
    }
  };

  it('on a slow link gets its world in the end, however long that takes', () => {
    slowly(25_000, 120_000);
    // 20 s were not enough, 40 are
    expect([sockets.length, net.connected]).toEqual([2, true]);
    net.reconnect();
    slowly(55_000, 300_000);
    expect(net.connected).toBe(true);
    expect(sockets.length).toBeLessThanOrEqual(5);
    const n = sockets.length;
    wait(300_000);
    expect(sockets).toHaveLength(n);
  });

  it('that is dead is noticed soon again once the link has been steady', () => {
    const until = (): number => { trip = () => null; const n = sockets.length; let ms = 0; while (net.connected && ms < 100_000) { wait(100); ms += 100; } expect(sockets).toHaveLength(n); trip = () => [2, 2]; return ms; };
    wait(5000);
    expect(until()).toBeLessThanOrEqual(6000);
    wait(5000); // quick, but not for long
    expect(until()).toBeGreaterThan(9000);
    wait(40_000);
    expect(until()).toBeLessThanOrEqual(6000);
    // much is coming, or the server holds its answers back: they say nothing then
    wait(40_000);
    last().onmessage!({ data: frame([S2.COLUMN, w => w.bytes(new Uint8Array(100_000))]) });
    expect(until()).toBeGreaterThan(19_000);
    wait(40_000);
    trip = () => null;
    wait(3500);
    last().onmessage!({ data: frame([S2.COLUMN]) });
    expect(until()).toBeGreaterThan(19_000);
  });

  it('may say nothing for longer when the server was given much to do, once', () => {
    wait(10_000);
    trip = () => null;
    wait(1500); // (a ping has had no answer already)
    net.wait();
    wait(15_000);
    expect([sockets.length, net.connected]).toEqual([1, true]);
    trip = () => [2, 2];
    wait(10_000);
    trip = () => null;
    wait(7000);
    expect(sockets).toHaveLength(2);
  });

  it('gets more time to open every time it did not, and from the beginning when the network is back', () => {
    last().drop();
    opens = null;
    const times: number[] = [];
    for (let i = 0; i < 5; i++) { while (last().readyState !== 0) wait(100); let ms = 0; while (last().readyState === 0) { wait(100); ms += 100; } times.push(Math.round(ms / 1000)); }
    expect(times).toEqual([8, 16, 32, 60, 60]);
    while (last().readyState !== 0) wait(100);
    wait(5000);
    page.say('online');
    wait(8100);
    expect(last().readyState).toBe(2);
  });

  it('is not judged by the time the page was hidden or stood still', () => {
    wait(1000);
    trip = () => null;
    wait(3000);
    page.hide(true);
    wait(600_000);
    expect(sockets).toHaveLength(1);
    page.hide(false);
    wait(3500);
    expect(sockets).toHaveLength(1);
    trip = () => [2, 2];
    wait(5000);
    expect([sockets.length, states]).toEqual([1, [true]]);
    // frozen without a word: the timers of before are the first to run
    trip = () => null;
    wait(3000);
    const real = performance.now.bind(performance);
    vi.spyOn(performance, 'now').mockImplementation(() => real() + 60_000);
    wait(2500);
    trip = () => [2, 2];
    wait(3000);
    expect([sockets.length, states]).toEqual([1, [true]]);
  });

  it('that does not open is given up after a while, but not in the background', () => {
    last().drop();
    opens = null;
    wait(500);
    expect(sockets).toHaveLength(2);
    wait(7900);
    expect(sockets[1].readyState).toBe(0);
    wait(200);
    expect(sockets[1].readyState).toBe(2);
    wait(1000);
    expect(sockets).toHaveLength(3);
    page.hide(true);
    wait(60_000);
    expect([sockets.length, last().readyState]).toEqual([3, 0]);
    // too late: nobody waits for it
    sockets[1].open();
    expect(net.connected).toBe(false);
    last().open();
    expect(net.connected).toBe(true);
  });
});

describe('a page that comes back', () => {
  for (const event of ['visibilitychange', 'pageshow', 'online']) it(`connects at once (${event}), and once`, () => {
    wait(100);
    page.hidden = true;
    opens = null;
    last().drop();
    for (let i = 0; i < 6; i++) { wait(10_000); if (last().readyState === 0) last().drop(); }
    const n = sockets.length;
    page.say(event); // still hidden: it waits as before
    expect(sockets).toHaveLength(n);
    page.hidden = false;
    opens = 0;
    page.say(event);
    page.say('online');
    expect(sockets).toHaveLength(n + 1);
    wait(20_000);
    expect([sockets.length, net.connected]).toEqual([n + 1, true]);
    // the waiting begins from the shortest again
    last().drop();
    wait(500);
    expect(sockets).toHaveLength(n + 2);
  });

  it('gets another connection at once when it asks for one, and only one', () => {
    wait(100);
    net.reconnect();
    expect([sockets.length, sockets[0].readyState]).toEqual([2, 2]);
    sockets[0].drop();
    wait(20_000);
    expect([sockets.length, net.connected, states]).toEqual([2, true, [true, false, true]]);
  });

  it('stays closed when it was closed', () => {
    wait(100);
    net.close();
    last().drop();
    page.say('online');
    wait(20_000);
    expect(sockets).toHaveLength(1);
  });
});

describe('a handler that throws', () => {
  it('costs its own message only: the bytes are acknowledged, the rest is handled, and it is said once', () => {
    const said = vi.spyOn(console, 'error').mockImplementation(() => undefined), got: number[] = [];
    onMessage = (type) => { if (type === S2.COLUMN) throw new Error('no'); got.push(type); };
    wait(100);
    const data = frame([S2.COLUMN, w => w.bytes(new Uint8Array(40_000))], [S.POSE]);
    for (let i = 0; i < 10; i++) last().onmessage!({ data });
    expect(last().acks).toEqual(Array.from({ length: 10 }, (_, i) => (i + 1) * data.byteLength));
    expect([got.length, said.mock.calls.length]).toEqual([10, 1]);
    // a frame that ends in the middle of a message: what is whole in it counts
    last().onmessage!({ data: frame([S.POSE], [S.POSE, w => w.f64(1)]).slice(0, -1) });
    expect([got.length, said.mock.calls.length]).toEqual([11, 2]);
  });
});
