/**
 * Smooth light: what the four corners of a block's side get from the cells around them.
 *
 * Each corner is the mean of four cells in the plane in front of the side: the one the side looks at, the two
 * beside it and the one between those. A dark (solid) cell counts 0.2 instead of 1 for ambient occlusion and
 * passes the light of the cell in front instead of its own none. When the cells in front of both neighbours are
 * closed, the corner cell cannot be seen and one of the neighbours stands in for it.
 */
import { FACE_CORNERS, PY, STEP } from './geometry.js';
import { Word, type Rules } from './states.js';

/** Per direction the two axes across it, in the order the game goes through them: 0 x, 1 y, 2 z. */
const FIRST_AXIS = [0, 0, 1, 0, 1, 1], SECOND_AXIS = [2, 2, 0, 1, 2, 2];
/** The neighbour along the first axis that stands in for every hidden corner from 1.16.5 on. */
const STAND_IN = [4, 5, 1, 4, 1, 0];

/** Pad steps per direction and vertex to the neighbours along both axes. */
const FIRST = new Int32Array(24), SECOND = new Int32Array(24);
for (let d = 0; d < 6; d++) for (let v = 0; v < 4; v++) {
  const corner = FACE_CORNERS[d][v], step = (axis: number): number => STEP[[4, 0, 2][axis] + corner[axis]];
  FIRST[d * 4 + v] = step(FIRST_AXIS[d]);
  SECOND[d * 4 + v] = step(SECOND_AXIS[d]);
}

const SKY = 63 << 6, BLOCK = 63;

export class Corners {
  /**
   * The sums of the last {@link compute}, one per vertex of the full side: block light 0..5, sky light 6..11
   * (0..60 each) and the number of dark cells 12..14.
   */
  readonly sum = new Int32Array(4);
  private readonly fill: Rules['fill'];
  private readonly fillAbove: number;
  private readonly oneSide: boolean;

  constructor(rules: Rules) { this.fill = rules.fill; this.fillAbove = rules.fillAbove; this.oneSide = rules.oneSide; }

  /**
   * For side `d` of the block at pad index `i`. `front`: the face lies in the side (or the block is a full cube to
   * the touch) and takes the cells in front of it; otherwise those around the block itself. `dip`: a cell without
   * light gives that of the one below it (`Rules.slabs`).
   */
  compute(cell: Uint32Array, i: number, d: number, front: boolean, dip = false): void {
    const n = STEP[d], base = front ? i + n : i, from = front || !(cell[i + n] & Word.opaque) ? i + n : i;
    const centre = (dip && !(cell[from] & Word.light) ? cell[from - PY] : cell[from]) & Word.light | cell[base] & Word.dark;
    const fills = (centre & BLOCK) > this.fillAbove || (centre & SKY) >> 6 > this.fillAbove;
    for (let v = 0; v < 4; v++) {
      const a = base + FIRST[d * 4 + v], b = base + SECOND[d * 4 + v];
      let corner = a + SECOND[d * 4 + v];
      if (!((cell[a + n] | cell[b + n]) & Word.permeable)) corner = this.oneSide ? base + STEP[STAND_IN[d]] : a;
      let p = cell[a] & Word.sum, q = cell[b] & Word.sum, r = cell[corner] & Word.sum;
      if (dip) {
        if (!(p & Word.light)) p |= cell[a - PY] & Word.light;
        if (!(q & Word.light)) q |= cell[b - PY] & Word.light;
        if (!(r & Word.light)) r |= cell[corner - PY] & Word.light;
      }
      if (fills) { p = this.filled(p, centre); q = this.filled(q, centre); r = this.filled(r, centre); }
      this.sum[v] = p + q + r + centre;
    }
  }

  private filled(w: number, centre: number): number {
    if (!(w & Word.light)) return w | centre & Word.light;
    if (this.fill === 'dark') return w;
    if (!(w & SKY)) w |= centre & SKY;
    if (this.fill === 'each' && !(w & BLOCK)) w |= centre & BLOCK;
    return w;
  }
}
