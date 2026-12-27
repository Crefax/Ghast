/**
 * Effects: the PARTICLES / EXPLOSION messages of revision 1 and the bolt (lightning.ts: java.util.Random,
 * LightningEntityRenderer's shape, the strike cycle). Particles: test/particles.
 */
import { describe, expect, it } from 'vitest';
import { messages, Reader, readExplosion, readParticles, S, writeExplosion, writeParticles, Writer, type ParticleMsg } from '../src/shared/protocol.js';
import { Bolt, boltTriangles, JavaRandom, Lightning } from '../src/render/lightning.js';

const msg = (frame: Uint8Array): Array<[number, Reader]> => [...messages(frame)];

describe('fx protocol', () => {
  it('round-trips PARTICLES and EXPLOSION (negative offsets, large coordinates)', () => {
    const list: ParticleMsg[] = [
      { id: 34, x: 1e6 + 0.25, y: 64.5, z: -30000.75, ox: 0.5, oy: 0.25, oz: 0, speed: 0.125, count: 7, data: 0 },
      { id: 37, x: 0, y: 0, z: 0, ox: 0, oy: 0, oz: 0, speed: 0, count: 0, data: (1 << 4) | 3 },
    ];
    const w = new Writer();
    writeParticles(w, list);
    writeExplosion(w, { x: 10.5, y: 64, z: -3.5, radius: 4, blocks: [[-4, 0, 3], [1, -2, -1]] });
    const [[t1, r1], [t2, r2]] = msg(w.done());
    expect(t1).toBe(S.PARTICLES);
    expect(readParticles(r1)).toEqual(list);
    expect(t2).toBe(S.EXPLOSION);
    expect(readExplosion(r2)).toEqual({ x: 10.5, y: 64, z: -3.5, radius: 4, blocks: [[-4, 0, 3], [1, -2, -1]] });
  });
});

describe('lightning', () => {
  it('java.util.Random gives the JDK sequence', () => {
    expect(new JavaRandom(42n).nextLong()).toBe(-5025562857975149833n);
    const r = new JavaRandom(0n);
    const ints = Array.from({ length: 5 }, () => r.nextInt(11));
    expect(ints.every(v => v >= 0 && v < 11)).toBe(true);
    expect(new JavaRandom(0n).nextInt(16)).toBe(new JavaRandom(0n).nextInt(16));
  });

  it('the bolt ends at its block (x + 0.5) and is 128 blocks high, 4 × 14 segments', () => {
    const tri = boltTriangles(123456789n);
    expect(tri.length).toBe(4 * 14 * 8 * 3 * 3);
    let top = 0;
    for (let i = 0; i < tri.length; i += 3) {
      top = Math.max(top, tri[i + 1]);
      if (tri[i + 1] === 0) { expect(Math.abs(tri[i] - 0.5)).toBeLessThan(0.8); expect(Math.abs(tri[i + 2] - 0.5)).toBeLessThan(0.8); }
    }
    expect(top).toBe(128);
  });

  it('strikes 1..3 times, flashes the sky while striking, then goes', () => {
    const l = new Lightning();
    l.add(0, 64, 0);
    let flashed = 0, ticks = 0;
    for (; ticks < 100 && l.bolts.length; ticks++) { l.tick(); if (l.flash(0) > 0) flashed++; }
    expect(flashed).toBeGreaterThan(0);
    expect(l.bolts.length).toBe(0);
    for (let t = 0; t < 3; t++) l.tick();
    expect(l.flash(0)).toBe(0);
    const b = new Bolt(0, 0, 0, () => 0.99);
    expect(b.living).toBe(3);
  });
});
