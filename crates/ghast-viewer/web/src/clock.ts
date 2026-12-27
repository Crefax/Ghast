/** Page time against the bot's time: how far behind the server's clock the picture is drawn; timings of the last frames. */
import { clamp } from './math.js';

/** The last `size` values of something measured (a ring: nothing is allocated per value). */
export class Samples {
  private readonly ring: Float64Array;
  private next = 0;
  count = 0;

  constructor(size = 120) { this.ring = new Float64Array(size); }

  push(v: number): void {
    this.ring[this.next] = v;
    this.next = (this.next + 1) % this.ring.length;
    if (this.count < this.ring.length) this.count++;
  }
  clear(): void { this.count = 0; this.next = 0; }

  /** Mean of the newest `n` (all: without it); 0 without any. */
  mean(n = this.count): number {
    const k = Math.min(n, this.count), size = this.ring.length;
    let sum = 0;
    for (let i = 1; i <= k; i++) sum += this.ring[(this.next - i + size) % size];
    return k ? sum / k : 0;
  }
  /** The value a share `q` (0..1) of them is not above; 0 without any. */
  quantile(q: number): number {
    return this.count ? this.ring.slice(0, this.count).sort()[Math.min(this.count - 1, Math.floor(this.count * q))] : 0;
  }
}

/** Game ticks (50 ms) of page time, for what the page animates itself. */
export class Ticker {
  /** Page time that is not ticked yet, ms. */
  private left = 0;
  /** `most`: ticks per frame; a page that was away does not catch up on the rest. */
  constructor(private readonly most: number) {}

  step(dt: number, tick: () => void): void {
    this.left += dt * 1000;
    for (let n = 0; this.left >= 50; n++) {
      this.left -= 50;
      if (n >= this.most) { this.left %= 50; break; }
      tick();
    }
  }
  /** Share of the next tick that has passed, 0..1. */
  get partial(): number { return this.left / 50; }
}

/** A pose this far from the server's clock is of another time, ms; the bot says one a second at least, so that long it counts. */
const LATE = 1000;
/** Poses that stay as late as they are (`SAME`, ms) for this long are no pile that is worked off: the clock is wrong, or the way is long. */
const SAME = 500, SETTLED = 3000;

/**
 * Whether anybody sees what happens now. A tab in the background gets no animation frames, while the messages still come;
 * a page that was frozen gets them all when it is back, some after its first picture. What is only an effect is not taken
 * then, it would all go off at once.
 */
export class Onlooker {
  private last = -Infinity;
  private lateAt = -Infinity;
  /** How late the poses are, and since when. */
  private lag = 0;
  private since = -Infinity;

  /** The browser asks for a picture. */
  picture(): void { this.last = performance.now(); }

  /**
   * A pose came, `lag` ms after the server's time in it. Before its time is as wrong as after it: the clock of a computer
   * that slept is behind until the server has answered, and it answers after all that has waited.
   */
  pose(lag: number): void {
    const now = performance.now();
    if (Math.abs(lag) <= LATE) { this.lateAt = this.since = -Infinity; this.lag = 0; return; }
    if (this.since === -Infinity || Math.abs(lag - this.lag) > SAME) { this.lag = lag; this.since = now; }
    this.lateAt = now - this.since < SETTLED ? now : -Infinity;
  }

  /** No picture for a second, or none yet, or what comes is old. */
  get away(): boolean { const now = performance.now(); return now - this.last > 1000 || now - this.lateAt < LATE; }
}

/**
 * The server's clock as the pictures see it. In a recording that stands still it stands too, and goes on from there
 * afterwards. In the live view it is the server's.
 */
export class PictureClock {
  /** How long it has stood in all, ms. */
  private stood = 0;
  private held: number | null = null;

  constructor(private readonly server: (at?: number) => number) {}

  /** Now, or at a page time as net.ts stamps frames. */
  serverNow(at?: number): number { return this.held ?? this.server(at) - this.stood; }
  /** A time the server names. While it stands still all that comes (a seek) is of this moment. */
  from(t: number): number { return this.held ?? t - this.stood; }

  get still(): boolean { return this.held !== null; }
  set still(v: boolean) {
    if (v === this.still) return;
    if (v) this.held = this.serverNow();
    else { this.stood = this.server() - this.held!; this.held = null; }
  }
}

/**
 * The bot's client tick at a moment of the server's clock (every pose names both). It drives the animated textures:
 * the clock itself, in ticks since 1970, does not fit in a shader's float, there it stands still for minutes.
 */
export class TickClock {
  /** Tick minus clock in ticks. */
  private offset: number | null = null;

  /** `exact`: the clock stands still, one tick more is one tick more. */
  pose(serverMs: number, tick: number, exact = false): void {
    const offset = tick - serverMs / 50;
    // late ticks shift it a little all the time; follow only when it is really another count (a new session, a seek)
    if (exact || this.offset === null || Math.abs(offset - this.offset) > 2) this.offset = offset;
  }

  /** The tick with its fraction; 0 before the first pose. */
  at(serverMs: number): number { return this.offset === null ? 0 : Math.max(0, serverMs / 50 + this.offset); }
}

/**
 * The delay the bot's pose is drawn with: just enough that the next pose is usually there before the picture needs
 * it (the 80th percentile of how late poses arrive and a few ms of margin).
 */
export class PoseDelay {
  private readonly lags: number[] = [];
  private readonly sorted: number[] = [];
  private target = 26;
  /** How late poses arrive, ms (80th percentile of the last 40). */
  lag = 20;
  /** The delay in use, ms. It follows the lag slowly: a jump of the delay would be a jerk of the camera. */
  value = 26;

  /** A pose arrived `lag` ms after the server's time in it. */
  arrived(lag: number): void {
    this.lags.push(lag);
    if (this.lags.length > 40) this.lags.shift();
    this.sorted.length = 0;
    for (const l of this.lags) this.sorted.push(l);
    this.sorted.sort((a, b) => a - b);
    this.lag = this.sorted[Math.floor(this.sorted.length * 0.8)];
    this.target = clamp(this.lag + 6, 4, 120);
  }

  /** One frame of `dt` seconds; the delay to draw it with. */
  step(dt: number): number {
    this.value += (this.target - this.value) * Math.min(1, dt * 2);
    return this.value;
  }
}
