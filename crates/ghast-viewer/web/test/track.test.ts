/** Pose samples → a smooth state (track.ts) and the replay control message (replay.ts). */
import { describe, expect, it } from 'vitest';
import { Track, type PoseSample } from '../src/track.js';
import { replayControl, span } from '../src/ui/replay.js';
import { C } from '../src/shared/protocol.js';

const sample = (t: number, x: number, yaw = 0): PoseSample => ({ t, x, y: 64, z: 0, yaw, pitch: 0, headYaw: yaw, flags: 0 });

describe('track', () => {
  it('interpolates between samples and keeps the flags of the nearer one', () => {
    const tr = new Track(100, 0);
    tr.push({ ...sample(0, 0), flags: 1 }); tr.push({ ...sample(50, 1), flags: 2 });
    expect(tr.raw(25)!.x).toBeCloseTo(0.5);
    expect(tr.raw(10)!.flags).toBe(1);
    expect(tr.raw(40)!.flags).toBe(2);
    expect(tr.raw(-10)!.x).toBe(0); // before the first sample: held
  });

  it('extrapolates past the newest sample, capped, and not across a long gap', () => {
    const tr = new Track(100, 0);
    tr.push(sample(0, 0)); tr.push(sample(50, 1));
    expect(tr.raw(75)!.x).toBeCloseTo(1.5);
    expect(tr.raw(150)!.x).toBeCloseTo(1 + 100 / 50); // at most 100 ms ahead
    const gap = new Track(100, 0);
    gap.push(sample(0, 0)); gap.push(sample(600, 1));
    expect(gap.raw(650)!.x).toBe(1);
  });

  it('turns the shortest way round (yaw wraps)', () => {
    const tr = new Track(100, 0);
    tr.push(sample(0, 0, Math.PI - 0.1)); tr.push(sample(50, 0, -Math.PI + 0.1));
    const mid = tr.raw(25)!.yaw;
    expect(Math.abs(Math.abs(mid) - Math.PI)).toBeLessThan(1e-6);
  });

  it('ignores older samples, replaces one of the same time, keeps at most 40', () => {
    const tr = new Track();
    tr.push(sample(10, 1)); tr.push(sample(5, 9));
    expect(tr.samples).toHaveLength(1);
    tr.push(sample(10, 2));
    expect(tr.newest()!.x).toBe(2);
    for (let i = 0; i < 100; i++) tr.push(sample(20 + i, i));
    expect(tr.samples).toHaveLength(40);
  });

  it('comes back to the last sample when nothing follows it (it stopped), and does not fall through the ground', () => {
    const tr = new Track(100, 0, 50, 1);
    tr.push(sample(0, 0)); tr.push({ ...sample(50, 1), y: 63.5, flags: 1 });
    expect(tr.raw(100)!.x).toBeCloseTo(2);
    expect(tr.raw(100)!.y).toBe(63.5); // it landed
    expect(tr.raw(200)!.x).toBeCloseTo(2);
    for (const t of [250, 400, 5000]) expect(tr.raw(t)!.x).toBe(1);
  });

  it('moves evenly at a constant speed, whatever the delay it is drawn with', () => {
    // 4.317 blocks/s, a sample every 50 ms that arrives 5 ms late, 60 frames a second
    for (const delay of [11, 30, 60]) {
      const tr = new Track(100, 70), even = 0.004317 * (1000 / 60);
      let next = 0, before = Number.NaN;
      for (let f = 0; f < 240; f++) {
        const now = 1000 + (f * 1000) / 60;
        for (; next * 50 + 1005 <= now; next++) tr.push(sample(next * 50 + 1000, next * 50 * 0.004317));
        const x = tr.at(now - delay, now)?.x ?? Number.NaN;
        if (f > 60) expect((x - before) / even, `delay ${delay}, frame ${f}`).toBeCloseTo(1, 4);
        before = x;
      }
    }
  });

  it('fades a misprediction out instead of snapping, but snaps on a teleport', () => {
    const tr = new Track(100, 60);
    tr.push(sample(0, 0)); tr.push(sample(50, 1));
    expect(tr.at(75, 1000)!.x).toBeCloseTo(1.5); // it was going to be at 2 by now...
    tr.push(sample(100, 1)); // ...but it had stopped at 1
    const shown = tr.at(91, 1016)!.x;
    expect(shown).toBeCloseTo(1.82); // the picture goes on from where it was heading
    let x = shown;
    for (let t = 1032; t < 1600; t += 16) { const n = tr.at(t - 925, t)!.x; expect(n).toBeLessThan(x); x = n; }
    expect(x).toBeCloseTo(1, 3);
    tr.push(sample(680, 1)); tr.push(sample(730, 50)); // a teleport: there at once, and not run on past it
    expect(tr.at(731, 1656)!.x).toBeCloseTo(50);
    expect(tr.at(760, 1685)!.x).toBeCloseTo(50);
  });

  it('spreads the first step after a rest over one interval, not over the rest', () => {
    const tr = new Track(60, 0, 100); // an entity: drawn 100 ms behind
    tr.push(sample(0, 0)); tr.push(sample(3000, 0.2));
    expect(tr.raw(2890)!.x).toBe(0); // the frame before it came
    expect(tr.raw(2900)!.x).toBe(0); // the frame it came in
    expect(tr.raw(2950)!.x).toBeCloseTo(0.1);
    // updates every 2 or 3 ticks are no rests (players and mobs before 26.x)
    tr.push(sample(3150, 0.5));
    expect(tr.raw(3075)!.x).toBeCloseTo(0.35);
    expect(tr.samples.filter(s => s.rest)).toHaveLength(1);
  });
});

describe('replay control', () => {
  it('writes C.REPLAY: f64 speed, f64 seek', () => {
    const v = new DataView(replayControl(4, 12_500));
    expect(v.byteLength).toBe(17);
    expect([v.getUint8(0), v.getFloat64(1, true), v.getFloat64(9, true)]).toEqual([C.REPLAY, 4, 12_500]);
    const keep = new DataView(replayControl(Number.NaN, -1));
    expect(Number.isNaN(keep.getFloat64(1, true))).toBe(true);
    expect(keep.getFloat64(9, true)).toBe(-1);
  });

  it('formats spans as m:ss', () => {
    expect([span(0), span(59_400), span(61_000), span(3_600_000), span(-5)]).toEqual(['0:00', '0:59', '1:01', '60:00', '0:00']);
  });
});
