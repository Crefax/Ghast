import { describe, expect, it } from 'vitest';
import { connect, linkBit } from '../../src/world/connectivity.js';
import { DOWN, EAST, UP, WEST } from '../../src/world/geometry.js';
import { column, store, world } from './fixture.js';

describe('sides of a section that see each other', () => {
  const f = world(), { stone, glass } = f.id;
  const links = (at: (x: number, y: number, z: number) => number): number => {
    const s = store(f, 0, 1);
    return connect(s, s.load(column(0, 0, 0, 1, at)));
  };

  it('are all of them in the open and none in rock', () => {
    expect(links(() => 0)).toBe(0x7fff);
    expect(links(() => stone)).toBe(0);
    expect(links(() => glass)).toBe(0x7fff);
  });

  it('are the ends of a tunnel', () => {
    expect(links((_x, y, z) => (y === 5 && z === 5 ? 0 : stone))).toBe(linkBit(WEST, EAST));
    expect(links((x, y, z) => (y === 5 && z === 5 && x !== 7 ? 0 : stone))).toBe(0);
    expect(links((x, y, z) => (z === 5 && ((y === 5 && x <= 7) || (x === 7 && y >= 5)) ? 0 : stone))).toBe(linkBit(WEST, UP));
  });

  it('are parted by a floor', () => {
    const l = links((_x, y) => (y === 8 ? stone : 0));
    expect(l & linkBit(UP, DOWN)).toBe(0);
    expect(l).toBe(0x7fff & ~linkBit(UP, DOWN));
  });
});
