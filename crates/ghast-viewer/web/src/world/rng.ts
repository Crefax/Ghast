/**
 * The game's position hash and the java.util.Random generator behind random block variants, position offsets
 * and the swamp's grass noise, in 32-bit pieces: a BigInt would be fifty times slower, and every visible
 * stone and grass block asks.
 */

/** Result of the last 64-bit operation: high and low half, as int32. */
let hi = 0, lo = 0;

/** (hi, lo) = a * b, wrapping. */
function mul64(aHi: number, aLo: number, bHi: number, bLo: number): void {
  const a0 = aLo & 0xffff, a1 = aLo >>> 16, b0 = bLo & 0xffff, b1 = bLo >>> 16;
  const low = a0 * b0;
  const mid = a1 * b0 + a0 * b1 + (low >>> 16);
  hi = (a1 * b1 + Math.floor(mid / 65536) + Math.imul(aHi, bLo) + Math.imul(aLo, bHi)) | 0;
  lo = ((mid & 0xffff) << 16) | (low & 0xffff);
}

/** (hi, lo) += b. */
function add64(bHi: number, bLo: number): void {
  const sum = (lo >>> 0) + (bLo >>> 0);
  hi = (hi + bHi + (sum > 0xffffffff ? 1 : 0)) | 0;
  lo = sum | 0;
}

/** The hash of a position before any shift (see `Visual` in shared/data.ts), as two int32 halves. */
export const seed = { hi: 0, lo: 0 };

export function hashPosition(x: number, y: number, z: number): void {
  const xs = Math.imul(x, 3129871);
  mul64(z >> 31, z | 0, 0, 116129781);
  const h1 = hi ^ (xs >> 31) ^ (y >> 31), l1 = lo ^ xs ^ y;
  mul64(h1, l1, h1, l1);
  mul64(hi, lo, 0, 42317861);
  const h2 = hi, l2 = lo;
  mul64(h1, l1, 0, 11);
  add64(h2, l2);
  seed.hi = hi; seed.lo = lo;
}

/** The low half alone: enough before 1.16.5, and cheap. */
export function hashPositionLow(x: number, y: number, z: number): number {
  const h = Math.imul(x, 3129871) ^ Math.imul(z, 116129781) ^ y;
  return (Math.imul(Math.imul(h, h), 42317861) + Math.imul(h, 11)) | 0;
}

/** Shifts {@link seed} right by 16 with its sign, as the versions from 1.16.5 on do. */
export function shiftSeed(): void {
  seed.lo = (seed.lo >>> 16) | (seed.hi << 16);
  seed.hi >>= 16;
}

/** One step of the generator behind blurred biome borders, on {@link seed}: s * (s * 6364136223846793005 + 1442695040888963407) + c. */
export function lcg(cHi: number, cLo: number): void {
  const sHi = seed.hi, sLo = seed.lo;
  mul64(sHi, sLo, 0x5851f42d, 0x4c957f2d);
  add64(0x14057b7e, 0xf767814f | 0);
  mul64(hi, lo, sHi, sLo);
  add64(cHi, cLo);
  seed.hi = hi; seed.lo = lo;
}

const M24 = 0x1000000;

/** java.util.Random: a 48-bit state in two halves of 24 bits. */
export class JavaRandom {
  private high = 0;
  private low = 0;

  /** From a 64-bit seed given as int32 halves. */
  setSeed(sHi: number, sLo: number): void {
    this.low = (sLo & 0xffffff) ^ 0xece66d;
    this.high = (((sHi & 0xffff) << 8) | (sLo >>> 24)) ^ 0x5de;
  }

  /** The next 32 bits as int32. */
  next32(): number {
    const l = this.low * 0xece66d + 0xb;
    const carry = Math.floor(l / M24);
    const h = this.high * 0xece66d + this.low * 0x5de + carry;
    this.low = l - carry * M24;
    this.high = h - Math.floor(h / M24) * M24;
    return (this.high * 256 + (this.low >>> 16)) | 0;
  }

  nextInt(bound: number): number {
    if ((bound & (bound - 1)) === 0) return Math.floor(bound * (this.next32() >>> 1) / 0x80000000);
    for (;;) {
      const v = this.next32() >>> 1, m = v % bound;
      if (v - m + (bound - 1) <= 0x7fffffff) return m;
    }
  }

  /** nextLong() into {@link seed}. */
  nextLong(): void {
    const h = this.next32(), l = this.next32();
    seed.hi = (h + (l >> 31)) | 0;
    seed.lo = l;
  }

  nextDouble(): number {
    const a = this.next32() >>> 6, b = this.next32() >>> 5;
    return (a * 0x8000000 + b) / 9007199254740992;
  }
}
