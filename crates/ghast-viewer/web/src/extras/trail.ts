/**
 * The way the bot went in the last minutes, as a line whose colour tells when: blue is long ago, yellow is now. It is
 * written down from the moment it is switched on. No GL.
 */
import type { LineSet } from './lines.js';

interface Point { t: number; x: number; y: number; z: number; /** A new line begins here: it was put somewhere else. */ first: boolean }

/** A point is kept when it is so far from the last one, blocks. */
const STEP = 0.25;
/** Farther than this in one step is no walking. */
const JUMP = 8;
/** Points on one straight line are left out up to this distance from it, blocks, and up to this length. */
const STRAIGHT = 0.04, LONGEST = 16;
/** Over the ground, so that it is seen on it. */
const UP = 0.12;

const RAMP = [0x3f51d8, 0xc0408c, 0xff7a45, 0xffd84a];

/** The colour of an age, 0 now .. 1 as old as they get. */
export function trailColor(age: number): number {
  const at = (1 - Math.max(0, Math.min(1, age))) * (RAMP.length - 1), i = Math.min(RAMP.length - 2, Math.floor(at)), k = at - i, a = RAMP[i], b = RAMP[i + 1];
  const mix = (shift: number): number => Math.round((a >> shift & 255) + ((b >> shift & 255) - (a >> shift & 255)) * k) << shift;
  return mix(16) | mix(8) | mix(0);
}

export class Trail {
  readonly points: Point[] = [];
  /** The time of the last place that was taken. */
  private taken = -Infinity;

  clear(): void { this.points.length = 0; this.taken = -Infinity; }

  /** Every place the server told since the last call; the page keeps only the last forty of them. */
  take(samples: ReadonlyArray<{ t: number; x: number; y: number; z: number }>, keep: number): void {
    let i = samples.length;
    while (i && samples[i - 1].t > this.taken) i--;
    for (; i < samples.length; i++) { const s = samples[i]; this.push(s.t, s.x, s.y, s.z, keep); this.taken = s.t; }
  }

  /** Where the bot is at a time (ms). What is older than `keep` ms goes. */
  push(t: number, x: number, y: number, z: number, keep: number): void {
    const { points: p } = this, last = p[p.length - 1];
    // (a recording that goes back)
    if (last && t < last.t) this.clear();
    while (p.length && p[0].t < t - keep) p.shift();
    if (p.length) p[0].first = true;
    const end = p[p.length - 1];
    if (!end) { p.push({ t, x, y, z, first: true }); return; }
    const way = Math.hypot(x - end.x, y - end.y, z - end.z);
    if (way < STEP) return;
    const before = p[p.length - 2];
    if (before && !end.first && way < JUMP && this.straight(before, end, x, y, z)) { end.t = t; end.x = x; end.y = y; end.z = z; return; }
    p.push({ t, x, y, z, first: way >= JUMP });
  }

  /** Whether the way from `a` over `b` to a place is one line. */
  private straight(a: Point, b: Point, x: number, y: number, z: number): boolean {
    const dx = x - a.x, dy = y - a.y, dz = z - a.z, l = Math.hypot(dx, dy, dz);
    if (l > LONGEST || l < 1e-6) return false;
    const k = ((b.x - a.x) * dx + (b.y - a.y) * dy + (b.z - a.z) * dz) / (l * l);
    return k > 0 && k < 1 && Math.hypot(a.x + dx * k - b.x, a.y + dy * k - b.y, a.z + dz * k - b.z) < STRAIGHT;
  }

  /** The line from the first point to where the bot is now. */
  lines(set: LineSet, now: number, keep: number, at: { x: number; y: number; z: number }): void {
    const { points: p } = this;
    set.begin(at.x, at.y, at.z);
    let was = 0;
    for (let i = 0; i < p.length; i++) {
      const b = p[i], color = trailColor((now - b.t) / keep);
      if (i && !b.first) { const a = p[i - 1]; set.add(a.x, a.y + UP, a.z, b.x, b.y + UP, b.z, was, color); }
      was = color;
    }
    const end = p[p.length - 1];
    if (end && Math.hypot(at.x - end.x, at.y - end.y, at.z - end.z) < JUMP) set.add(end.x, end.y + UP, end.z, at.x, at.y + UP, at.z, was, trailColor(0));
  }
}
