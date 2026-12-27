/**
 * Which sides of a section see each other through its non-opaque cells: the page's visibility graph walks from
 * section to section by it, so that caves behind rock are neither meshed nor drawn.
 */
import { StateFlag } from '../shared/data.js';
import type { Store } from './store.js';

/** The bit of a pair of sides (`a !== b`, in any order) in {@link Store.links}. */
export function linkBit(a: number, b: number): number { return LINK[a * 6 + b]; }
/** Every side sees every other. */
export const ALL_LINKS = 0x7fff;

const LINK = new Uint16Array(36);
/** The pairs among a set of sides (bits by direction). */
const PAIRS = new Uint16Array(64);
{
  let n = 0;
  for (let a = 0; a < 6; a++) for (let b = a + 1; b < 6; b++) LINK[a * 6 + b] = LINK[b * 6 + a] = 1 << n++;
  for (let set = 0; set < 64; set++) for (let a = 0; a < 6; a++) for (let b = a + 1; b < 6; b++) if (set >> a & 1 && set >> b & 1) PAIRS[set] |= LINK[a * 6 + b];
}

/** The sides a cell touches, and the cells that touch one. */
const SIDES = new Uint8Array(4096);
const RIM: number[] = [];
for (let c = 0; c < 4096; c++) {
  const x = c & 15, z = c >> 4 & 15, y = c >> 8;
  SIDES[c] = (y === 0 ? 1 : 0) | (y === 15 ? 2 : 0) | (z === 0 ? 4 : 0) | (z === 15 ? 8 : 0) | (x === 0 ? 16 : 0) | (x === 15 ? 32 : 0);
  if (SIDES[c]) RIM.push(c);
}

const seen = new Uint8Array(4096), queue = new Uint16Array(4096);

/** Computes {@link Store.links} of a section by flooding its open cells from the rim. */
export function connect(store: Store, s: number): number {
  // fewer opaque cells than one layer cannot part the section
  if (store.opaque[s] < 256) return (store.links[s] = ALL_LINKS);
  if (store.opaque[s] === 4096) return (store.links[s] = 0);
  const { flags } = store.states, p = store.palette[s], cells = store.cells[s];
  for (let c = 0; c < 4096; c++) seen[c] = flags[p[cells[c]]] & StateFlag.Opaque;
  let links = 0;
  for (const start of RIM) {
    if (seen[start]) continue;
    let sides = 0, head = 0, tail = 1;
    queue[0] = start;
    seen[start] = 1;
    while (head < tail) {
      const c = queue[head++], at = SIDES[c];
      sides |= at;
      if (!(at & 1) && !seen[c - 256]) { seen[c - 256] = 1; queue[tail++] = c - 256; }
      if (!(at & 2) && !seen[c + 256]) { seen[c + 256] = 1; queue[tail++] = c + 256; }
      if (!(at & 4) && !seen[c - 16]) { seen[c - 16] = 1; queue[tail++] = c - 16; }
      if (!(at & 8) && !seen[c + 16]) { seen[c + 16] = 1; queue[tail++] = c + 16; }
      if (!(at & 16) && !seen[c - 1]) { seen[c - 1] = 1; queue[tail++] = c - 1; }
      if (!(at & 32) && !seen[c + 1]) { seen[c + 1] = 1; queue[tail++] = c + 1; }
    }
    links |= PAIRS[sides];
    if (links === ALL_LINKS) break;
  }
  return (store.links[s] = links);
}
