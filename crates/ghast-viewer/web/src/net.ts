/// <reference lib="dom" />
/**
 * The page's side of the wire: one WebSocket (binary, no socket.io), clock sync with PING/PONG
 * (offset from the lowest-RTT sample), ACKs of the chunk bytes received (the server's flow-control
 * window), byte counters for the overlay, reconnect with backoff: at once when somebody comes back to the page, and
 * also when the socket is dead without having said so.
 */
import { C, S, Reader, messages } from './shared/protocol.js';
import { S2 } from './shared/protocol2.js';

/** So long after the last sample the drift is not followed any further, ms: a slope from a few seconds says nothing about minutes. */
const AHEAD_MS = 5000;
/** A sample is wrong by half its round trip at most: this much more, ms, and a clock was set or stood still (a computer that slept). */
const JUMP_MS = 50;
/**
 * A socket that has said nothing (no answer and nothing else) for so long after a ping is dead, ms: on a link that has
 * shown to be quick, and on any other or while much is coming (a frame is only heard of when all of it is here, and the
 * server answers no pings behind a lot of data). One that does not open, after so long.
 */
const ANSWER_MS = 5000, SLOW_ANSWER_MS = 20_000, OPEN_MS = 8000;
/** Every socket given up doubles that, up to this: a slow link must get its world in the end. After so much time of regular answers it begins anew. */
const MAX_WAIT_MS = 60_000, STEADY_MS = 30_000;
/** Quick: so many answers in a row within this time, and no more bytes than this in the last second. */
const QUICK_ANSWERS = 3, QUICK_MS = 1000, QUICK_BYTES = 64 << 10;
/** Answers farther apart than this are not regular; something else that comes when one has been due for so long says that the server holds them back, ms. */
const REGULAR_MS = 3000, HELD_BACK_MS = 2000;
/** A timer that is later than this says nothing about the socket: the page itself stood still, ms. */
const LATE_MS = 1000;
const RETRY_MS = 500, MAX_RETRY_MS = 10_000;

/** What the browser says about the page and the network. */
export interface PageEvents {
  readonly hidden: boolean;
  on(event: 'visibilitychange' | 'pageshow' | 'online', f: () => void): void;
}
const browser: PageEvents = {
  get hidden() { return document.hidden; },
  on(event, f) { if (event === 'visibilitychange') document.addEventListener(event, f); else addEventListener(event, f); },
};

export const clientNow = (): number => performance.timeOrigin + performance.now();

export interface NetStats { rtt: number; offset: number; bytesPerSec: number; total: number; chunkBytes: number }

export class Net {
  private ws: WebSocket | null = null;
  private pingTimer = 0;
  private samples: Array<{ at: number; rtt: number; offset: number }> = [];
  /** Offset drift (ms per ms) and the client time the offset line starts at. */
  private drift = 0;
  private offsetAt = 0;
  /** Client time of the last sample. */
  private sampledAt = 0;
  private chunkBytes = 0;
  private ackedAt = 0;
  private bytesWindow: Array<[number, number]> = [];
  private retry = RETRY_MS;
  private retryTimer = 0;
  /** Runs while the socket owes a sign of life; 0: it does not. */
  private owed = 0;
  /** Sockets given up since the link was last steady, and since one last opened. */
  private cuts = 0;
  private unopened = 0;
  /** Quick answers in a row; when the first ping without an answer went out (0: none); since when answers come regularly, and the last one. */
  private quick = 0;
  private asked = 0;
  private steadyFrom = 0;
  private answeredAt = 0;
  /** Between connect() and close(). */
  private wanted = false;
  /** Types of messages whose handler has failed: said once each. */
  private readonly failed = new Set<number>();
  /** Server clock − client clock (ms) and the last round trip. */
  offset = 0;
  rtt = 0;
  total = 0;
  connected = false;

  constructor(private readonly url: string, private readonly onMessage: (type: number, r: Reader, frameAt: number) => void,
    private readonly onState: (connected: boolean, why?: string) => void, private readonly page: PageEvents = browser) {
    for (const event of ['visibilitychange', 'pageshow', 'online'] as const) page.on(event, () => this.wake());
  }

  /** Estimated server time now (or at a client time). */
  serverNow(at = clientNow()): number { return at + this.offsetFor(at); }
  offsetFor(at: number): number { return this.offset + this.drift * (Math.min(at, this.sampledAt + AHEAD_MS) - this.offsetAt); }

  connect(): void {
    this.wanted = true;
    clearTimeout(this.retryTimer);
    const ws = new WebSocket(this.url);
    ws.binaryType = 'arraybuffer';
    this.ws = ws;
    // (a socket that was given up may still open, speak and close: nobody listens to it)
    ws.onopen = () => {
      if (this.ws !== ws) return;
      this.heard();
      this.connected = true; this.retry = RETRY_MS;
      this.unopened = this.quick = this.asked = this.answeredAt = 0;
      this.chunkBytes = 0; this.ackedAt = 0; this.samples = [];
      this.onState(true);
      this.check();
      clearInterval(this.pingTimer);
      this.pingTimer = window.setInterval(() => this.check(), 1000);
    };
    ws.onmessage = (e) => {
      if (this.ws !== ws) return;
      this.heard();
      this.frame(new Uint8Array(e.data as ArrayBuffer));
    };
    ws.onclose = (e) => { if (this.ws === ws) this.lost(e.reason || undefined); };
    this.check();
  }

  close(): void { this.wanted = false; clearTimeout(this.retryTimer); this.ws?.close(); }

  /** Another connection instead of this one, at once: it begins with the whole world. (Without a socket the next one does so anyway.) */
  reconnect(): void {
    const { ws } = this;
    if (!ws || !this.wanted) return;
    this.lost();
    ws.close();
    this.connect();
  }

  /** The socket is gone: the next one after a while. */
  private lost(why?: string): void {
    this.ws = null;
    this.connected = false;
    clearInterval(this.pingTimer);
    this.heard();
    if (this.wanted) {
      clearTimeout(this.retryTimer);
      this.retryTimer = window.setTimeout(() => this.connect(), this.retry);
      this.retry = Math.min(MAX_RETRY_MS, this.retry * 2);
    }
    this.onState(false, why);
  }

  /** The page was shown or hidden, or the network is back. */
  private wake(): void {
    if (this.page.hidden) { this.heard(); this.asked = 0; return; } // timers are held back now, and nobody waits
    this.retry = RETRY_MS;
    // (it may hang since there was no network)
    if (this.ws && !this.connected) { this.unopened = 0; this.heard(); }
    if (this.ws) this.check(); else if (this.wanted) this.connect();
  }

  /** Asks the socket for a sign of life, and gives it up when none comes in time. Only on a visible page: in the background neither timers nor messages come when they should. */
  private check(): void {
    if (this.connected) this.ping();
    if (this.page.hidden) return;
    if (this.connected && !this.asked) this.asked = clientNow();
    if (this.owed) return;
    const ms = this.patience, due = clientNow() + ms;
    this.owed = window.setTimeout(() => {
      this.owed = 0;
      if (clientNow() - due > LATE_MS) { this.check(); return; }
      const { ws } = this;
      if (this.connected) this.cuts++; else this.unopened++;
      this.lost();
      ws?.close();
    }, ms);
  }

  /** How long the socket may say nothing. */
  private get patience(): number {
    if (!this.connected) return Math.min(MAX_WAIT_MS, OPEN_MS * 2 ** this.unopened);
    const quick = this.quick >= QUICK_ANSWERS && this.stats().bytesPerSec <= QUICK_BYTES;
    return Math.min(MAX_WAIT_MS, (quick ? ANSWER_MS : SLOW_ANSWER_MS) * 2 ** this.cuts);
  }

  private answered(at: number, rtt: number): void {
    this.quick = rtt < QUICK_MS ? this.quick + 1 : 0;
    if (at - this.answeredAt > REGULAR_MS) this.steadyFrom = at; else if (at - this.steadyFrom >= STEADY_MS) this.cuts = 0;
    this.answeredAt = at;
    this.asked = 0;
  }

  private heard(): void { clearTimeout(this.owed); this.owed = 0; }

  /** What was sent keeps the server busy: it may say nothing for longer than usual. */
  wait(): void { this.quick = 0; this.heard(); }

  send(b: ArrayBuffer): void { if (this.ws?.readyState === 1) this.ws.send(b); }

  private ping(): void {
    const b = new ArrayBuffer(9), v = new DataView(b);
    v.setUint8(0, C.PING); v.setFloat64(1, clientNow(), true);
    this.send(b);
  }

  private frame(buf: Uint8Array): void {
    const at = clientNow();
    this.total += buf.length;
    this.bytesWindow.push([at, buf.length]);
    // pruned here, not only in stats(): that runs only with the debug overlay open, and the list grew for good
    while (at - this.bytesWindow[0][0] > 1000) this.bytesWindow.shift();
    const all: Array<[number, Reader]> = [];
    try { for (const m of messages(buf)) all.push(m); } catch (e) { this.fail(-1, e); }
    // first of all, whatever becomes of the messages: bytes that are never acknowledged close the server's window for good
    if (all.some(([type]) => type === S.CHUNK || type === S2.COLUMN)) {
      this.chunkBytes += buf.length;
      // ACK every 32 KB (and the first column at once): the server keeps at most its window unacknowledged
      if (this.chunkBytes - this.ackedAt >= 32 * 1024 || this.ackedAt === 0) this.ack();
      else setTimeout(() => this.ack(), 30);
    }
    if (this.asked && at - this.asked > HELD_BACK_MS) this.quick = 0;
    for (const [type, r] of all) {
      try { if (type === S.PONG) this.pong(r, at); else this.onMessage(type, r, at); } catch (e) { this.fail(type, e); }
    }
  }

  /** (-1: the frame itself) */
  private fail(type: number, e: unknown): void {
    if (this.failed.has(type)) return;
    this.failed.add(type);
    console.error(type < 0 ? 'a frame of the server:' : `message ${type} of the server:`, e);
  }

  private ack(): void {
    if (this.chunkBytes === this.ackedAt) return;
    this.ackedAt = this.chunkBytes;
    const b = new ArrayBuffer(9), v = new DataView(b);
    v.setUint8(0, C.ACK); v.setFloat64(1, this.chunkBytes, true);
    this.send(b);
  }

  /**
   * Clock offset from the PONGs: the low-RTT samples of the last ~10 s, fitted as a line over time so
   * two clocks that drift apart (a slewing NTP, WSL) still line up; serverNow() extrapolates the line.
   */
  private pong(r: Reader, at: number): void {
    const sent = r.f64(), server = r.f64();
    const rtt = at - sent, offset = server - (sent + rtt / 2);
    this.rtt = rtt;
    this.answered(at, rtt);
    if (Math.abs(offset - this.offsetFor(at)) > rtt / 2 + JUMP_MS) this.samples = [];
    this.sampledAt = at;
    this.samples.push({ at, rtt, offset });
    if (this.samples.length > 10) this.samples.shift();
    let minRtt = Infinity;
    for (const s of this.samples) minRtt = Math.min(minRtt, s.rtt);
    const good = this.samples.filter(s => s.rtt <= minRtt * 1.5 + 2);
    if (good.length >= 3) {
      const t0 = good[0].at;
      let n = 0, sx = 0, sy = 0, sxx = 0, sxy = 0;
      for (const s of good) { const x = s.at - t0; n++; sx += x; sy += s.offset; sxx += x * x; sxy += x * s.offset; }
      const den = n * sxx - sx * sx;
      const slope = den > 0 ? (n * sxy - sx * sy) / den : 0;
      this.drift = Math.abs(slope) < 0.1 ? slope : 0;
      this.offsetAt = t0; this.offset = (sy - this.drift * sx) / n;
    } else {
      this.drift = 0; this.offsetAt = at; this.offset = good[good.length - 1].offset;
    }
  }

  stats(): NetStats {
    const now = clientNow();
    while (this.bytesWindow.length && now - this.bytesWindow[0][0] > 1000) this.bytesWindow.shift();
    let bytes = 0;
    for (const [, n] of this.bytesWindow) bytes += n;
    return { rtt: this.rtt, offset: this.offset, bytesPerSec: bytes, total: this.total, chunkBytes: this.chunkBytes };
  }
}
