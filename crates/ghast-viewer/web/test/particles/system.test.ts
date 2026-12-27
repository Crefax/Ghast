/** How particles move, live and look, against numbers worked out by hand; the pool; the numbers for the GPU. */
import { describe, expect, it } from 'vitest';
import { KINDS } from '../../src/render/particles/kinds.js';
import { WORDS, type ParticleSystem } from '../../src/render/particles/system.js';
import { WATER } from '../../src/world/box.js';
import { census, dice, living, particles, seeded } from './fixture.js';

const HALF = dice(0.5);
const run = (s: ParticleSystem, ticks: number): void => { for (let i = 0; i < ticks; i++) s.tick(); };

describe('motion', () => {
  it('of smoke: rises faster and faster, shows its eight pictures, is gone after 13 ticks', () => {
    // all dice 0.5: 8 / 0.6 = 13 ticks, 0.1 · 1.5 · 0.75 large, grey 0.15; a tenth of the push of 0.1 upwards
    const { s } = particles(26, HALF), p = s.add('smoke', 0.5, 10, 0.5)!;
    expect([p.life, p.size, p.r]).toEqual([13, expect.closeTo(0.1125, 6), expect.closeTo(0.15, 6)]);
    expect(p.vy).toBeCloseTo(0.01, 6);
    s.tick();
    expect(p.y).toBeCloseTo(10.014, 6); // 0.01 + 0.004
    s.tick();
    expect(p.y).toBeCloseTo(10.014 + 0.014 * 0.96 + 0.004, 6);
    expect(p.picture).toBe(Math.floor(2 * 7 / 13));
    run(s, 10); expect(p.picture).toBe(Math.floor(12 * 7 / 13));
    run(s, 2); expect(s.count).toBe(0);
  });

  it('of a flame: hardly moves, shrinks to half, goes through blocks', () => {
    const { s, site } = particles(26, HALF), p = s.add('flame', 0.5, 10, 0.5)!;
    expect(p.life).toBe(17);
    site.put(0, 10, 0, 1);
    run(s, 17);
    // a hundredth of the push, a little slower in every tick: 0.001 · (1 - 0.96^17) / 0.04
    expect(p.y).toBeCloseTo(10 + 0.001 * (1 - 0.96 ** 17) / 0.04, 6);
    const out = new Float32Array(WORDS);
    s.fill(out, new Uint32Array(out.buffer), { x: 0, y: 0, z: 0 }, [1, 0, 0], [0, 1, 0], 0);
    expect(out[3]).toBeCloseTo(0.15 * 0.5, 6);
  });

  it('of a critical hit: 0.4 of the speed, 0.7 of it from tick to tick, six ticks', () => {
    // (the first of them is over when it comes, but not in the old versions)
    for (const [era, more] of [[26, 5], [8, 6]] as const) {
      const { s } = particles(era, HALF), p = s.add('crit', 0, 10, 0, 1, 0, 0)!;
      expect([p.life, p.age, p.vx]).toEqual([6, 6 - more, expect.closeTo(more === 5 ? 0.28 : 0.4, 6)]);
      run(s, more);
      expect(p.x).toBeCloseTo(0.4 * (1 - 0.7 ** 6) / 0.3, 6);
      expect(p.b / p.r).toBeCloseTo(0.9 ** 6, 6);
      s.tick(); expect(s.count).toBe(0);
    }
  });

  it('of a piece of a block: falls by 0.04 more a tick, lies still from 1.14 on, slides before', () => {
    for (const [era, slides] of [[26, false], [8, true]] as const) {
      const { s, f } = particles(era, dice(0.9, 0.2, 0.7)), p = s.add('block', 0.5, 0.05, 0.5, 0, 0, 0, { block: f.id.stone })!;
      const { vy } = p;
      s.tick(); expect(p.y).toBeCloseTo(0.05 + vy - 0.04, 6);
      p.life = 60;
      run(s, 40);
      expect([p.y, p.ground]).toEqual([0, true]);
      p.vx = 0.1; const { x } = p;
      run(s, 3);
      expect(p.x > x).toBe(slides);
    }
  });

  it('of the smoke over a campfire: 0.07 a tick, fades in its last sixty', () => {
    const { s } = particles(26, HALF), p = s.add('campfire_cosy_smoke', 0, 1, 0, 0, 0.07, 0)!;
    expect([p.life, p.size]).toEqual([105, expect.closeTo(0.45, 6)]);
    run(s, 45); expect([p.y, p.a]).toEqual([expect.closeTo(1 + 45 * 0.071, 2), expect.closeTo(0.885, 6)]);
    run(s, 30); expect(p.a).toBeCloseTo(0.9 - 31 * 0.015, 6);
    // one over a hay block lives three times as long
    expect(s.add('campfire_signal_smoke', 0, 1, 0)!.life).toBe(305);
  });

  it('of a drop: hangs for 40 ticks, falls, splashes', () => {
    const { s } = particles(26, seeded(3));
    s.add('dripping_water', 0.5, 3, 0.5);
    run(s, 40); expect(census(s)).toEqual({ dripping_water: 1 });
    // it sinks by 0.0012 a tick and keeps a fiftieth of its speed
    expect(s.pool[0].y).toBeCloseTo(3 - 40 * 0.0012 * 1.02, 4);
    s.tick(); expect(census(s)).toEqual({ falling_water: 1 });
    // three blocks at 0.06 more a tick: ten ticks, 0.06 · 10 · 11 / 2 = 3.3
    run(s, 9); expect(census(s)).toEqual({ falling_water: 1 });
    run(s, 2); expect(census(s)).toEqual({ splash: 1 });
    // lava lies there for a while, and glows
    const { s: hot } = particles(26, seeded(3));
    hot.add('falling_lava', 0.5, 1, 0.5); run(hot, 8);
    expect(census(hot)).toEqual({ landing_lava: 1 });
  });

  it('of a leaf: slowly down, along with the wind, gone where it lands', () => {
    const { s } = particles(26, HALF), p = s.add('cherry_leaves', 0.5, 10, 0.5)!;
    run(s, 100);
    // 0.25 · 1.2 · 0.0025 more a tick
    expect(p.y).toBeCloseTo(10 - 0.00075 * 100 * 101 / 2, 4);
    expect(p.x).toBeGreaterThan(0.5);
    run(s, 100); expect(s.count).toBe(0);
  });

  it('of bubbles: only in water', () => {
    const { s, site, f } = particles();
    s.add('bubble', 0.5, 5.5, 0.5); s.tick(); expect(s.count).toBe(0);
    for (let y = 4; y < 8; y++) site.put(0, y, 0, f.id.water);
    expect(site.shapeAt(0, 5, 0)).toBe(WATER);
    const p = s.add('bubble', 0.5, 5.5, 0.5)!; run(s, 3); expect(p.y).not.toBe(5.5); expect(s.count).toBe(1);
  });

  it('of rain: hops up and is gone in what it falls on', () => {
    const { s } = particles(26, seeded(5));
    for (let i = 0; i < 50; i++) s.add('rain', 0.5, 0, 0.5);
    s.tick(); expect(living(s).every((p) => p.y > 0)).toBe(true);
    run(s, 40); expect(s.count).toBe(0);
  });

  it('of a portal: a block above its place first, then to it', () => {
    const { s } = particles(26, HALF), p = s.add('portal', 0, 5, 0, 2, 0, 0)!;
    s.tick(); expect(p.x).toBeGreaterThan(2); expect(p.y).toBeGreaterThan(5.9);
    p.age = p.life - 1; s.tick(); expect([p.x, p.y]).toEqual([0, 5]);
  });

  it('of what makes others: an explosion throws six in each of eight ticks', () => {
    const { s } = particles();
    s.add('explosion_emitter', 0, 5, 0, 1);
    let most = 0;
    for (let i = 0; i < 8; i++) { const before = census(s).explosion ?? 0; s.tick(); most = Math.max(most, (census(s).explosion ?? 0) - before); }
    expect(most).toBeLessThanOrEqual(6); expect(census(s).explosion_emitter).toBeUndefined(); expect(census(s).explosion).toBeGreaterThan(30);
  });

  it('has a life, a picture and a finite way for every type', () => {
    const { s, f } = particles(26, seeded(11)), data = { block: f.id.stone, item: { id: 'minecraft:bread' }, target: [1, 6, 1] as [number, number, number], ticks: 9, color: 0x336699 }, none = ['barrier', 'item_slime', 'item_snowball', 'item_cobweb'];
    for (const name of Object.keys(KINDS).filter((n) => !none.includes(n))) {
      s.clear();
      const p = s.add(name, 0.5, 5, 0.5, 0.1, 0.1, 0.1, data);
      expect(p, name).not.toBeNull();
      expect(p!.life, name).toBeGreaterThan(0);
      for (let i = 0; i < 1200 && s.count; i++) { s.tick(); for (const q of living(s)) if (!Number.isFinite(q.x + q.y + q.z + q.size + q.r + q.g + q.b + q.a + q.roll)) throw new Error(`${name}: not a number`); }
      expect(s.count, `${name} never ends`).toBe(0);
    }
  });
});

describe('the pool', () => {
  it('takes no more than its limit and uses its objects again', () => {
    const { s } = particles();
    s.limit = 100;
    for (let i = 0; i < 150; i++) s.add('smoke', 0, 5, 0);
    expect(s.count).toBe(100);
    const all = new Set(s.pool);
    run(s, 60); expect(s.count).toBe(0);
    for (let i = 0; i < 50; i++) s.add('flame', 0, 5, 0);
    expect(living(s).every((p) => all.has(p))).toBe(true); expect(s.pool).toHaveLength(100);
  });

  it('leaves out what is far away, a third when there are to be fewer, all when there are to be none', () => {
    const { s } = particles();
    expect(s.add('smoke', 33, 0, 0)).toBeNull(); expect(s.add('smoke', 31, 0, 0)).not.toBeNull();
    // but not an explosion, and nothing that is always seen
    expect(s.add('explosion', 60, 0, 0)).not.toBeNull(); expect(s.add('smoke', 60, 0, 0, 0, 0, 0, {}, true)).not.toBeNull();
    s.clear(); s.level = 1;
    for (let i = 0; i < 3000; i++) s.add('smoke', 0, 5, 0);
    expect(s.count).toBeGreaterThan(1900); expect(s.count).toBeLessThan(2100);
    s.clear(); s.level = 0;
    expect(s.add('explosion', 0, 0, 0)).toBeNull();
  });

  it('knows only what the version has a picture for, and gives the rest the plainest motion', () => {
    const { s } = particles(8, seeded(), ['flame', 'something_new']);
    expect(s.add('cherry_leaves', 0, 5, 0)).toBeNull(); expect(s.has('flame')).toBe(true); expect(s.has('cherry_leaves')).toBe(false);
    const p = s.add('something_new', 0, 5, 0)!;
    expect(p.life).toBeLessThanOrEqual(40); run(s, 41); expect(s.count).toBe(0);
  });
});

describe('the numbers of a picture', () => {
  const eye = { x: 0, y: 4, z: 0 }, right = [1, 0, 0], up = [0, 0.8, 0.6];
  const fill = (s: ParticleSystem, part = 0): { f: Float32Array; w: Uint32Array; n: number } => { const f = new Float32Array(16 * WORDS), w = new Uint32Array(f.buffer); return { f, w, n: s.fill(f, w, eye, right, up, part) }; };

  it('put a particle between two ticks, turned to the camera, with its picture and light', () => {
    const { s } = particles(26, HALF), p = s.add('smoke', 1, 5, 2)!;
    s.tick();
    const { f, w, n } = fill(s, 0.5);
    expect(n).toBe(1);
    expect([...f.subarray(0, 3)]).toEqual([1, expect.closeTo(1.007, 5), 2]);
    expect([f[3], f[7], f[8]].map((v) => v / p.size)).toEqual([expect.closeTo(1, 5), expect.closeTo(0.8, 5), expect.closeTo(0.6, 5)]);
    // the first of its pictures lies at 56, 8 of 64 × (32 + 12 · 16)
    expect([...f.subarray(9, 13)]).toEqual([56 / 64, expect.closeTo(8 / 224, 6), 8 / 64, expect.closeTo(8 / 224, 6)]);
    expect([f[14], w[15] & 0xff, w[15] >> 8 & 0xff, w[15] >> 16]).toEqual([-1, 255, 0, 0]);
    expect(w[13]).toBe((255 << 24 | 38 << 16 | 38 << 8 | 38) >>> 0);
  });

  it('have what is mixed after what is cut out', () => {
    const { s, f: { id } } = particles(26, HALF);
    s.add('effect', 0, 5, 0); s.add('smoke', 0, 5, 0); s.add('block', 0, 5, 0, 0, 0, 0, { block: id.glass });
    for (const p of living(s)) p.age = 1;
    const { f, w, n } = fill(s);
    expect(n).toBe(3);
    expect([0, 1, 2].map((i) => w[i * WORDS + 15] >> 16)).toEqual([0, 0xff, 0xff]);
    // a piece of the glass: a quarter of its texture
    expect([f[2 * WORDS + 14], f[2 * WORDS + 9], f[2 * WORDS + 11]]).toEqual([103, 0.375, 0.25]);
  });

  it('are bright for flames at their end and explosions always', () => {
    const { s } = particles(26, HALF), p = s.add('flame', 0, 5, 0)!;
    s.add('explosion', 0, 5, 0);
    p.age = p.life;
    const { w } = fill(s);
    expect([w[15] & 0xffff, w[WORDS + 15] & 0xffff]).toEqual([0xffff, 0xffff]);
  });
});
