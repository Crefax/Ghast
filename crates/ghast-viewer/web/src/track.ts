/**
 * Timestamped samples → a smooth state at any time: interpolation between samples, linear
 * extrapolation past the newest (capped), and an error offset that absorbs mispredictions over
 * `smoothMs` instead of snapping.
 *
 * The server sends a sample only when something changed, so a pause between two samples is a rest,
 * not a slow move, and silence after the newest one means it stopped there.
 */
import { lerp, lerpAngle } from './math.js';

export interface PoseSample {
  t: number; x: number; y: number; z: number; yaw: number; pitch: number; headYaw: number; flags: number;
  /** Put in by push(): the state before this sample was a rest, there is no motion to run on from. */
  rest?: boolean;
}

const empty = (): PoseSample => ({ t: 0, x: 0, y: 0, z: 0, yaw: 0, pitch: 0, headYaw: 0, flags: 0 });
/** A step longer than this between two samples is a teleport (blocks): it is neither run on nor smoothed. */
const TELEPORT = 4;

export class Track {
  readonly samples: PoseSample[] = [];
  /** Bumps on every new sample (the latency probe and the error smoothing look at it). */
  version = 0;
  private readonly err = { x: 0, y: 0, z: 0, yaw: 0, pitch: 0 };
  private seenVersion = 0;
  /** The newest two samples the last frame knew: they say where it would be now without the ones since. */
  private seenLast: PoseSample | null = null;
  private seenPrev: PoseSample | null = null;
  private lastAt = 0;
  private readonly out = empty();
  private readonly old = empty();

  /**
   * `stepMs`: how long the first step after a rest takes (the sender's usual interval, or how far behind the
   * newest sample the track is drawn); a gap of more than two of them is a rest. `groundFlag`: the sample flag of
   * "stands on the ground" (it does not fall on), 0 when the flags do not say.
   */
  constructor(private readonly maxExtrapolateMs = 100, private readonly smoothMs = 60, private readonly stepMs = 50, private readonly groundFlag = 0) {}

  push(s: PoseSample): void {
    const last = this.samples[this.samples.length - 1];
    if (last && s.t <= last.t) {
      if (s.t === last.t) this.samples[this.samples.length - 1] = s;
      else return;
    } else {
      // it stood where it was until one step ago; without this the first step is spread over the whole rest
      if (last && s.t - last.t > 2 * this.stepMs) this.samples.push({ ...last, t: s.t - this.stepMs, rest: true });
      this.samples.push(s);
    }
    while (this.samples.length > 40) this.samples.shift();
    this.version++;
  }

  newest(): PoseSample | undefined { return this.samples[this.samples.length - 1]; }

  clear(): void {
    this.samples.length = 0;
    this.seenLast = this.seenPrev = null;
    this.zeroError();
  }

  private zeroError(): void { const e = this.err; e.x = e.y = e.z = e.yaw = e.pitch = 0; }

  /** The state at t ≥ last.t from the newest two samples alone. */
  private ahead(last: PoseSample, prev: PoseSample | null | undefined, t: number, out: PoseSample): PoseSample {
    out.t = t; out.x = last.x; out.y = last.y; out.z = last.z; out.yaw = last.yaw; out.pitch = last.pitch; out.headYaw = last.headYaw; out.flags = last.flags;
    if (!prev || prev.rest || last.t - prev.t > 500 || last.t === prev.t) return out;
    const dx = last.x - prev.x, dy = last.y - prev.y, dz = last.z - prev.z;
    if (Math.abs(dx) + Math.abs(dy) + Math.abs(dz) > TELEPORT) return out;
    // the motion runs on, then (nothing came: it stopped) back to the last sample as fast
    const past = t - last.t, max = this.maxExtrapolateMs;
    const k = (past <= max ? past : Math.max(0, 2 * max - past)) / (last.t - prev.t);
    out.x += dx * k; out.z += dz * k;
    if (dy > 0 || !(last.flags & this.groundFlag)) out.y += dy * k;
    // rotation only half way (bots turn in steps that stop)
    out.yaw = lerpAngle(last.yaw, lerpAngle(prev.yaw, last.yaw, 1 + k), 0.5);
    return out;
  }

  /** Raw state at time t (no smoothing), written to `out`. */
  raw(t: number, out: PoseSample = empty()): PoseSample | null {
    const ss = this.samples;
    if (!ss.length) return null;
    const last = ss[ss.length - 1];
    if (t >= last.t) return this.ahead(last, ss[ss.length - 2], t, out);
    let i = ss.length - 1;
    while (i > 0 && ss[i - 1].t > t) i--;
    const b = ss[i], a = i ? ss[i - 1] : b;
    const f = i ? (t - a.t) / Math.max(1e-6, b.t - a.t) : 0;
    out.t = t; out.x = lerp(a.x, b.x, f); out.y = lerp(a.y, b.y, f); out.z = lerp(a.z, b.z, f);
    out.yaw = lerpAngle(a.yaw, b.yaw, f); out.pitch = lerp(a.pitch, b.pitch, f); out.headYaw = lerpAngle(a.headYaw, b.headYaw, f);
    out.flags = f < 0.5 ? a.flags : b.flags;
    return out;
  }

  /**
   * Smoothed state for a frame at time t (`now` is the wall clock in ms, for the error decay). The object is the
   * track's own: the next call overwrites it.
   */
  at(t: number, now: number): PoseSample | null {
    const out = this.raw(t, this.out);
    if (!out) return null;
    if (this.smoothMs <= 0) return out;
    const dt = this.lastAt ? Math.min(100, now - this.lastAt) : 0;
    this.lastAt = now;
    const e = this.err, k = Math.exp(-dt / this.smoothMs);
    e.x *= k; e.y *= k; e.z *= k; e.yaw *= k; e.pitch *= k;
    if (this.version !== this.seenVersion) {
      // new samples moved the prediction for this very moment: the difference is the error, and it fades out. (The
      // picture of the last frame is no measure for it: that one is a frame of real motion behind.)
      if (this.seenLast && t >= this.seenLast.t) {
        const old = this.ahead(this.seenLast, this.seenPrev, t, this.old);
        e.x += old.x - out.x; e.y += old.y - out.y; e.z += old.z - out.z;
        e.yaw += lerpAngle(0, old.yaw - out.yaw, 1); e.pitch += old.pitch - out.pitch;
        if (Math.abs(e.x) + Math.abs(e.y) + Math.abs(e.z) > TELEPORT) this.zeroError();
      }
      this.seenVersion = this.version;
      this.seenLast = this.samples[this.samples.length - 1]; this.seenPrev = this.samples[this.samples.length - 2] ?? null;
    }
    out.x += e.x; out.y += e.y; out.z += e.z; out.yaw += e.yaw; out.pitch += e.pitch;
    return out;
  }
}
