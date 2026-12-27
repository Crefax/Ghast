/** Frame statistics and the delay of the picture (clock.ts). */
import { describe, expect, it } from 'vitest';
import { PoseDelay, Samples, TickClock } from '../src/clock.js';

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
