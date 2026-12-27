/** Two-dimensional simplex noise over a permutation that java.util.Random shuffles: the game's biome noises. */
import { JavaRandom } from './rng.js';

const GRADIENTS = [[1, 1], [-1, 1], [1, -1], [-1, -1], [1, 0], [-1, 0], [1, 0], [-1, 0], [0, 1], [0, -1], [0, 1], [0, -1]];
const SKEW = 0.5 * (Math.sqrt(3) - 1), UNSKEW = (3 - Math.sqrt(3)) / 6;

export class Simplex {
  private readonly permutation = new Uint8Array(256).map((_, i) => i);

  constructor(seed: number) {
    const r = new JavaRandom(), p = this.permutation;
    r.setSeed(0, seed);
    // the generator's own offsets come first; the biome noises leave them out
    r.nextDouble(); r.nextDouble(); r.nextDouble();
    for (let i = 0; i < 256; i++) {
      const j = i + r.nextInt(256 - i), v = p[i];
      p[i] = p[j];
      p[j] = v;
    }
  }

  /** About -1..1. */
  at(x: number, y: number): number {
    const p = this.permutation;
    const s = (x + y) * SKEW, i = Math.floor(x + s), j = Math.floor(y + s), t = (i + j) * UNSKEW;
    const x0 = x - (i - t), y0 = y - (j - t), right = x0 > y0 ? 1 : 0;
    const corner = (di: number, dj: number, dx: number, dy: number): number => {
      const f = 0.5 - dx * dx - dy * dy;
      if (f < 0) return 0;
      const g = GRADIENTS[p[(i + di & 255) + p[j + dj & 255] & 255] % 12];
      return f * f * f * f * (g[0] * dx + g[1] * dy);
    };
    return 70 * (corner(0, 0, x0, y0) + corner(right, 1 - right, x0 - right + UNSKEW, y0 - 1 + right + UNSKEW) + corner(1, 1, x0 - 1 + 2 * UNSKEW, y0 - 1 + 2 * UNSKEW));
  }
}
