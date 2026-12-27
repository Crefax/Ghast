/** The visibility graph (render/visibility.ts): lines cast through random worlds must never meet a section it leaves out. */
import { describe, expect, it } from 'vitest';
import { frustum, mat4, multiply, perspective, viewFromYawPitch } from '../src/math.js';
import { Visibility, type Eye, type SectionList } from '../src/render/visibility.js';
import { connect } from '../src/world/connectivity.js';
import { Has } from '../src/world/store.js';
import { column, random, store, world } from './world/fixture.js';

const f = world(), MIN = -32, ROWS = 5, HALF = 3, TOP = MIN + ROWS * 16;
type Solid = (x: number, y: number, z: number) => boolean;

/** Planes that let everything through. */
const EVERYWHERE = new Float32Array(24).map((_, i) => (i % 4 === 3 ? 1 : 0));
const eye = (x: number, y: number, z: number, planes = EVERYWHERE, now = 0): Eye => ({ now, planes, cam: { x, y, z, yaw: 0, pitch: 0 } });

/** Worlds with something to hide: rock with caves of some size, floors with shafts, or nearly nothing. */
function worldOf(seed: number): Solid {
  const next = random(seed), kind = seed % 4, a = 5 + next(9), b = 5 + next(9), c = 5 + next(9), share = [0.1, 0.35, -0.2, 0.55][next(4)];
  const cave: Solid = (x, y, z) => Math.sin(x / a + seed) + Math.sin(y / b + seed * 2) + Math.sin(z / c + seed * 3) < share * 3;
  const shaft: Solid = (x, z) => (x & 15) === (seed & 15) && (z & 15) === 5;
  if (kind === 0) return (x, y, z) => y < 20 && cave(x, y, z);
  if (kind === 1) return (x, y, z) => y % 11 === 0 && !shaft(x, z, 0);
  if (kind === 2) return (x, y, z) => y < 30 && ((y !== 3 && y !== 4) || ((x & 31) !== 7 && (z & 31) !== 9)) && !shaft(x, z, 0);
  return cave;
}

/** The world as the worker would describe it; `missing` columns are not loaded. */
function load(solid: Solid, missing: ReadonlySet<string>): Visibility {
  const s = store(f, MIN, ROWS), v = new Visibility();
  v.configure(MIN, ROWS);
  for (let cz = -HALF; cz <= HALF; cz++) for (let cx = -HALF; cx <= HALF; cx++) {
    if (missing.has(`${cx},${cz}`)) continue;
    const slot = s.load(column(cx, cz, MIN, ROWS, (x, y, z) => (solid(x, y, z) ? f.id.stone : 0)));
    const at = slot * ROWS;
    v.links(cx, cz, Uint16Array.from({ length: ROWS }, (_, sy) => connect(s, at + sy)), s.has.slice(at, at + ROWS).map(h => h & Has.Drawn));
  }
  return v;
}

/** Follows a line until it meets something solid or is far outside; `enter` gets a point of every section it comes into. */
function cast(solid: Solid, o: number[], d: number[], enter: (x: number, y: number, z: number) => void): void {
  const at = o.map(Math.floor), step = d.map(Math.sign), next = o.map((v, i) => (d[i] > 0 ? at[i] + 1 - v : at[i] - v) / d[i]);
  let last = '';
  for (let n = 0; n < 400; n++) {
    const [x, y, z] = at, section = `${x >> 4},${y >> 4},${z >> 4}`;
    if (section !== last) { last = section; enter(x, y, z); }
    if (solid(x, y, z)) return;
    const i = next[0] < next[1] && next[0] < next[2] ? 0 : next[1] < next[2] ? 1 : 2;
    at[i] += step[i];
    next[i] += Math.abs(1 / d[i]);
  }
}

const names = (l: SectionList): string[] => Array.from({ length: l.count }, (_, i) => `${l.cx[i]},${l.sy[i]},${l.cz[i]}`);

describe('the visibility graph', () => {
  it('hides nothing a line from the camera can reach', () => {
    let hidden = 0, all = 0;
    for (let seed = 1; seed <= 8; seed++) {
      const inWorld = worldOf(seed), next = random(seed * 77), missing = new Set(seed % 3 ? [] : [`${next(5) - 2},${next(5) - 2}`, `${next(5) - 2},${next(5) - 2}`]);
      const solid: Solid = (x, y, z) => y >= MIN && y < TOP && x >= -HALF * 16 && x < HALF * 16 + 16 && z >= -HALF * 16 && z < HALF * 16 + 16
        && !missing.has(`${x >> 4},${z >> 4}`) && inWorld(x, y, z);
      const v = load(solid, missing), r = (n: number): number => next(n * 64) / 64;
      const cameras: number[][] = [[0, TOP + 40, 0], [r(90), MIN - 20, -r(90)], [150, r(60), 20], [-90, 70, -120]];
      for (const m of missing) { const [cx, cz] = m.split(',').map(Number); cameras.push([cx * 16 + 8, 5, cz * 16 + 8]); }
      for (let tries = 0; cameras.length < 14 && tries < 4000; tries++) {
        const p = [r(96) - 48, MIN + r(ROWS * 16), r(96) - 48];
        if (!solid(Math.floor(p[0]), Math.floor(p[1]), Math.floor(p[2]))) cameras.push(p);
      }
      for (const [x, y, z] of cameras) {
        const list = v.update(eye(x + 0.013, y + 0.017, z + 0.011), false, 1000), seen = new Set(names(list));
        for (let i = 0; i < 500; i++) {
          const d = [next(2001) - 1000.5, next(2001) - 1000.5, next(2001) - 1000.5];
          cast(solid, [x + 0.013, y + 0.017, z + 0.011], d, (bx, by, bz) => {
            if (!v.sees(bx, by, bz)) throw new Error(`world ${seed}: from ${x} ${y} ${z} the section at ${bx} ${by} ${bz} is hidden`);
          });
        }
        // the list has what is reached and drawn, nearest first
        let before = 0;
        for (let i = 0; i < list.count; i++) {
          const far = Math.abs(list.cx[i] - Math.floor(x / 16)) + Math.abs(list.sy[i] - Math.floor((y - MIN) / 16)) + Math.abs(list.cz[i] - Math.floor(z / 16));
          if (far < before) throw new Error(`not sorted: ${far} after ${before}`);
          before = far;
        }
        const everything = new Set(names(v.update(eye(x, y, z), true, 1000)));
        expect([...seen].filter(n => !everything.has(n))).toEqual([]);
        all += everything.size; hidden += everything.size - seen.size;
      }
    }
    expect(hidden / all).toBeGreaterThan(0.15); // it does hide something, though half of these worlds are mostly open
  }, 30_000);

  it('sees a cave only through its opening', () => {
    // rock up to y 0; a room at the height -20 in the column 2,0; `open`: a shaft up from it
    const rock = (open: boolean): Solid => (x, y, z) => y < 0 && !(x >= 34 && x < 44 && z >= 4 && z < 12 && y >= -24 && y < -18) && !(open && x === 40 && z === 8 && y >= -24);
    const room = [2, 0, 0];
    expect(names(load(rock(false), new Set()).update(eye(8, 20, 8), false, 1000))).not.toContain(room.join());
    const v = load(rock(true), new Set());
    expect(names(v.update(eye(40, 20, 8), false, 1000))).toContain(room.join());
    // from inside the room the other caves and the far surface are hidden, but not when the camera is in the rock itself
    const from = names(v.update(eye(40, -20, 8), false, 1000)).length;
    expect(names(v.update(eye(40, -20, 14), true, 1000)).length).toBeGreaterThan(from);
  });

  it('leaves out what is not in the frustum or too far away', () => {
    const v = load((_x, y) => y < 0, new Set()), m = mat4(), view = mat4(), planes = new Float32Array(24);
    multiply(m, perspective(mat4(), 1.2, 1, 0.05, 512), viewFromYawPitch(view, 0, 0)); // looking to -z
    frustum(m, planes);
    const seen = names(v.update(eye(8, 10, 8, planes), false, 1000));
    expect(seen).toContain('0,1,-3');
    expect(seen).not.toContain('0,1,2');
    expect(names(v.update(eye(8, 10, 8, planes), false, 20))).not.toContain('0,1,-3');
  });

  it('follows what the worker says: columns that go, and blocks where nothing was', () => {
    const v = load((_x, y) => y < 0, new Set());
    expect(names(v.update(eye(8, 10, 8), false, 1000))).not.toContain('1,3,1');
    v.has(1, 3, 1);
    expect(names(v.update(eye(8, 10, 8), false, 1000))).toContain('1,3,1');
    v.drop(1, 1);
    expect(names(v.update(eye(8, 10, 8), false, 1000))).not.toContain('1,3,1');
    v.clear();
    expect(v.update(eye(8, 10, 8), false, 1000).count).toBe(0);
  });
});

describe('what the worker is to mesh', () => {
  it('is what is reached, first what is in view; said once and not too often', () => {
    const v = load((_x, y) => y < 0, new Set()), m = mat4(), planes = new Float32Array(24);
    frustum(multiply(m, perspective(mat4(), 1.2, 1, 0.05, 512), viewFromYawPitch(mat4(), 0, 0)), planes);
    const from = (now: number, x = 8): Eye => eye(x, 10, 8, planes, now);
    v.update(from(0), false, 1000);
    const want = v.want(from(0))!, at = (cx: number, sy: number, cz: number): number => want.data[(cx - want.cx + want.width * (cz - want.cz)) * ROWS + sy];
    expect([want.cx, want.cz, want.width, want.data.length]).toEqual([-HALF, -HALF, HALF * 2 + 1, (HALF * 2 + 1) ** 2 * ROWS]);
    expect(at(0, 1, -3)).toBe(2); // the ground ahead
    expect(at(0, 1, 2)).toBe(1); // behind
    expect(at(0, 0, 0)).toBe(0); // below the surface
    expect(v.want(from(500))).toBeNull(); // nothing new
    v.update(from(501, 24), false, 1000);
    expect(v.want(from(501, 24))).not.toBeNull();
    v.update(from(520, 60), false, 1000);
    expect(v.want(from(520, 60))).toBeNull(); // a moment ago
    expect(v.want(from(620, 60))).not.toBeNull();
    v.clear();
    expect(v.want(from(630, 60))).toBeNull(); // no world, nothing to want
  });
});
