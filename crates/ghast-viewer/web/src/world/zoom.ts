/**
 * From 1.15 to 26.3 the server sends biomes in cells of 4 x 4 x 4 blocks, and the client blurs their borders: every
 * cell has a random point in it, and a block belongs to the cell whose point is the nearest of the eight around it.
 */
import { lcg, seed } from './rng.js';

export class BiomeZoom {
  /** The cell the last {@link find} chose, in units of four blocks. */
  x = 0;
  y = 0;
  z = 0;
  private readonly hi: number;
  private readonly lo: number;
  /**
   * Points of the cells asked for last: which cell is in a slot, and its point's shift on the three axes. The slot is
   * the cell's place in a box of 16 x 8 x 16, more than what is around one column: those never drive each other out.
   */
  private readonly keys = new Float64Array(2048).fill(-1);
  private readonly shifts = new Float64Array(2048 * 3);

  /** `seedText`: a signed 64-bit number. `flat`: heights do not matter. */
  constructor(seedText: string, readonly flat: boolean) {
    const s = BigInt.asUintN(64, BigInt(seedText));
    this.hi = Number(s >> 32n) | 0;
    this.lo = Number(s & 0xffffffffn) | 0;
  }

  /** The lower of the two levels of cells a height may belong to. */
  level(by: number): number { return (this.flat ? 0 : by) - 2 >> 2; }

  /** The cell a block (world position) belongs to: one of the eight from (bx - 2 >> 2, level(by), bz - 2 >> 2) up. */
  find(bx: number, by: number, bz: number): void {
    const x = bx - 2, y = (this.flat ? 0 : by) - 2, z = bz - 2, cx = x >> 2, cy = y >> 2, cz = z >> 2;
    const fx = (x & 3) / 4, fy = (y & 3) / 4, fz = (z & 3) / 4, { shifts } = this;
    let best = Infinity;
    for (let i = 0; i < 8; i++) {
      const dx = i >> 2, dy = i >> 1 & 1, dz = i & 1, p = this.point(cx + dx, cy + dy, cz + dz);
      const ax = fx - dx + shifts[p], ay = fy - dy + shifts[p + 1], az = fz - dz + shifts[p + 2], d = az * az + ay * ay + ax * ax;
      if (d < best) { best = d; this.x = cx + dx; this.y = cy + dy; this.z = cz + dz; }
    }
  }

  /** Where a cell's point is in {@link shifts}. */
  private point(x: number, y: number, z: number): number {
    // what the slot does not say: with it 24 + 24 + 10 bits, a world thirty million blocks wide each way and 4096 high
    const key = ((x >> 4 & 0xfffff) * 0x100000 + (z >> 4 & 0xfffff)) * 128 + (y >> 3 & 127), slot = x & 15 | (z & 15) << 4 | (y & 7) << 8, p = slot * 3;
    if (this.keys[slot] !== key) {
      this.keys[slot] = key;
      seed.hi = this.hi; seed.lo = this.lo;
      lcg(x >> 31, x); lcg(y >> 31, y); lcg(z >> 31, z);
      lcg(x >> 31, x); lcg(y >> 31, y); lcg(z >> 31, z);
      for (let a = 0; a < 3; a++) {
        this.shifts[p + a] = (((seed.lo >>> 24 | seed.hi << 8) & 1023) / 1024 - 0.5) * 0.9;
        lcg(this.hi, this.lo);
      }
    }
    return p;
  }
}
