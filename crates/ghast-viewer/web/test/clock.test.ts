/** Frame statistics and the delay of the picture (clock.ts). */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { Onlooker, PoseDelay, Samples, TickClock } from '../src/clock.js';

describe('samples', () => {
  it('keeps the newest values: mean of all or of the last few, quantiles', () => {
    const s = new Samples(5);
    expect([s.mean(), s.quantile(0.95)]).toEqual([0, 0]);
    for (const v of [100, 100, 1, 2, 3, 4, 5]) s.push(v);
    expect(s.count).toBe(5);
    expect([s.mean(), s.mean(2), s.mean(50)]).toEqual([3, 4.5, 3]);
    expect([s.quantile(0), s.quantile(0.5), s.quantile(0.95), s.quantile(1)]).toEqual([1, 3, 5, 5]);
    s.clear();
    s.push(7);
    expect([s.mean(), s.quantile(0.5)]).toEqual([7, 7]);
  });
});

describe('onlooker', () => {
  let now: number, o: Onlooker;
  beforeEach(() => { now = 5000; vi.spyOn(performance, 'now').mockImplementation(() => now); o = new Onlooker(); });
  afterEach(() => { vi.restoreAllMocks(); });
  /** Poses of these lags, `every` ms of page time apart, with pictures between them; whether anybody saw what came with each. */
  const poses = (every: number, ...lags: number[]): boolean[] => lags.map((lag) => { now += every; o.picture(); o.pose(lag); return !o.away; });

  it('looks while there are pictures', () => {
    expect(o.away).toBe(true);
    o.picture(); expect(o.away).toBe(false);
    now += 1001; expect(o.away).toBe(true);
  });

  it('does not see what has waited in a page that was frozen, and sees again with the first pose of now', () => {
    expect(poses(5, 60_000, 40_000, 20_000, 1500, 20, 10)).toEqual([false, false, false, false, true, true]);
    // the clock stood still with the computer: the poses seem to be of later and later, until the server has said its time
    expect(poses(5, 0, -20_000, -40_000, -60_000, 10)).toEqual([true, false, false, false, true]);
    // a bot that stands says little: nothing is held against it for long
    poses(5, 2000); now += 1000; o.picture();
    expect(o.away).toBe(false);
  });

  it('gets used to a clock that stays wrong', () => {
    const seen = poses(50, ...Array<number>(100).fill(7000));
    expect([seen.indexOf(true), seen.lastIndexOf(false)]).toEqual([60, 59]);
    expect(poses(50, 7100, 6900, 20)).toEqual([true, true, true]);
    // slowly worked off is not the same
    expect(poses(100, ...Array.from({ length: 50 }, (_, i) => 30_000 - i * 500)).some(Boolean)).toBe(false);
  });

  it('is not disturbed by a late tick', () => { expect(poses(50, 20, 900, 850, 20)).toEqual([true, true, true, true]); });
});

describe('tick clock', () => {
  it('counts the bot\'s ticks by the server clock, evenly over late poses, and follows a new count', () => {
    const c = new TickClock(), t0 = 1_798_000_000_000;
    expect(c.at(t0)).toBe(0);
    c.pose(t0, 100);
    expect(c.at(t0 + 25)).toBeCloseTo(100.5, 3);
    c.pose(t0 + 70, 101); // this tick came 20 ms late
    expect(c.at(t0 + 100)).toBeCloseTo(102, 3);
    c.pose(t0 + 1000, 5000); // another session
    expect(c.at(t0 + 1050)).toBeCloseTo(5001, 3);
    // what a shader gets of it moves; the clock itself would not
    expect(Math.fround(c.at(t0 + 1050) % 65536)).not.toBe(Math.fround(c.at(t0 + 1100) % 65536));
    expect(Math.fround(t0 / 50)).toBe(Math.fround(t0 / 50 + 20));
  });
});

describe('pose delay', () => {
  it('goes to just over the usual lag, without a jump', () => {
    const d = new PoseDelay();
    for (let i = 0; i < 40; i++) d.arrived(i % 10 === 0 ? 300 : 40); // one in ten is very late
    expect(d.lag).toBe(40);
    let before = d.value;
    for (let f = 0; f < 600; f++) { const v = d.step(1 / 60); expect(Math.abs(v - before)).toBeLessThan(1); before = v; }
    expect(before).toBeCloseTo(46, 3);
  });
});
