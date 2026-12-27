/**
 * One section → quads (vertex.ts) for the solid, cut-out and blended pass. Every visible face is its own quad, lit
 * at its four corners as the game does (ao.ts). Works on flat tables and allocates nothing per block, so buried
 * blocks cost a handful of reads.
 */
import { StateFlag } from '../shared/data.js';
import { Corners } from './ao.js';
import { Q } from './bake.js';
import { FluidMesher } from './fluid.js';
import { DOWN, EAST, NORTH, padIndex, PX, PY, PZ, SOUTH, STEP, UP, WEST } from './geometry.js';
import type { Pad } from './pad.js';
import { hashPosition, hashPositionLow, JavaRandom, seed, shiftSeed } from './rng.js';
import { Hide, Kind, Tint, Word, type Choice, type States } from './states.js';
import type { Tints } from './tint.js';
import { POS_SCALE, QUAD_WORDS } from './vertex.js';

const COVER = Word.cover;

/** Turns the state of a block into the one its neighbours make of it (legacy18.ts); the position is the pad section's. */
export interface NeighbourLook { look(states: Uint16Array, i: number, state: number, wx: number, wy: number, wz: number): number }

export interface MeshOptions {
  /** Smooth light and ambient occlusion; without it a face has the light of the cell in front of it. */
  smooth: boolean;
  /** Brightness of a face by the direction it looks in; the Nether of the versions from 1.16 on has its own. */
  shades: ArrayLike<number>;
}
export const SHADES = [0.5, 1, 0.8, 0.8, 0.6, 0.6], NETHER_SHADES = [0.9, 0.9, 0.8, 0.8, 0.6, 0.6];

/** Views into the mesher's own buffers: valid until the next section. */
export interface SectionMesh {
  /** Whole quads, {@link QUAD_WORDS} each: solid, cut out, blended. */
  passes: [Uint32Array, Uint32Array, Uint32Array];
  /** Blocks for the entity renderer: cell index and server state in turn. */
  entities: Uint32Array;
}

export class Mesher {
  readonly options: MeshOptions = { smooth: true, shades: SHADES };
  private readonly out = [0, 1, 2].map(() => new Uint32Array(QUAD_WORDS * 4096));
  private readonly length = [0, 0, 0];
  private entities = new Uint32Array(256);
  private readonly corners: Corners;
  private readonly fluids: FluidMesher;
  /** The state's own glow lights its flat faces; 1.8.9 takes that of the cell in front. */
  private readonly ownGlow: boolean;
  /** Brightness 0..255 by shade direction and number of dark cells of four. */
  private readonly bright = new Uint8Array(6 * 5);
  private readonly rng = new JavaRandom();
  private readonly picks: number[] = [];

  constructor(private readonly facts: States, private readonly tints: Tints, private readonly look: NeighbourLook | null) {
    this.corners = new Corners(facts.rules);
    this.fluids = new FluidMesher(facts, this);
    this.ownGlow = !facts.rules.offsetByHeight;
    this.setShades(SHADES);
  }

  setShades(shades: ArrayLike<number>): void {
    this.options.shades = shades;
    for (let d = 0; d < 6; d++) for (let dark = 0; dark < 5; dark++) this.bright[d * 5 + dark] = Math.floor(Math.floor((1 - 0.2 * dark) * 255 + 1e-6) * shades[d]);
  }

  mesh(pad: Pad): SectionMesh {
    const { facts, length } = this, { kind, hide } = facts, { cell } = pad;
    length[0] = length[1] = length[2] = 0;
    let entities = 0;
    this.tints.begin(pad.slot, pad.sy);
    for (let y = 0; y < 16; y++) for (let z = 0; z < 16; z++) {
      const step = pad.solid && y > 0 && y < 15 && z > 0 && z < 15 ? 15 : 1;
      for (let x = 0, i = padIndex(0, y, z); x < 16; x += step, i += step) {
        // most of a world is rock in rock: every neighbour covers the side it turns to the block
        if (cell[i] & Word.opaque && cell[i - PY] >> COVER + UP & cell[i + PY] >> COVER + DOWN & cell[i - PZ] >> COVER + SOUTH & cell[i + PZ] >> COVER + NORTH
          & cell[i - PX] >> COVER + EAST & cell[i + PX] >> COVER + WEST & 1) continue;
        let state = pad.states[i];
        const k = kind[state];
        if (!k) continue;
        if (k & Kind.Fluid) this.fluids.draw(pad, i, x, y, z, state);
        if (k & Kind.Entity) {
          if (entities + 2 > this.entities.length) { const more = new Uint32Array(entities * 2); more.set(this.entities); this.entities = more; }
          this.entities[entities++] = x | z << 4 | y << 8;
          this.entities[entities++] = facts.native[state];
        }
        if (k & Kind.Neighbours && this.look) state = this.look.look(pad.states, i, state, pad.wx, pad.wy, pad.wz);
        if (!(kind[state] & Kind.Model)) continue;
        if (facts.first[state] < 0) facts.resolve(state);
        // the sides something can be seen on
        const culled = facts.culled[state], h = hide[state];
        let open = culled & 64;
        for (let d = 0; d < 6; d++) {
          if (!(culled >> d & 1)) continue;
          const front = cell[i + STEP[d]], whole = front >> Word.cover + (d ^ 1) & 1;
          if (whole && h >> d & 1) continue;
          if ((h & Hide.ask || whole || (front & Word.covers && h >> d & 1)) && facts.hides(state, pad.states[i + STEP[d]], d)) continue;
          open |= 1 << d;
        }
        if (open) this.block(pad, i, x, y, z, state, open);
      }
    }
    return { passes: [this.view(0), this.view(1), this.view(2)], entities: this.entities.subarray(0, entities) };
  }

  private view(pass: number): Uint32Array { return this.out[pass].subarray(0, this.length[pass]); }

  /** Makes room for one more quad and returns where it goes. */
  private room(pass: number): number {
    const at = this.length[pass];
    if (at + QUAD_WORDS > this.out[pass].length) {
      const more = new Uint32Array(this.out[pass].length * 2);
      more.set(this.out[pass]);
      this.out[pass] = more;
    }
    this.length[pass] = at + QUAD_WORDS;
    return at;
  }

  private block(pad: Pad, i: number, x: number, y: number, z: number, state: number, open: number): void {
    const { facts } = this, choice = facts.choice[state];
    let px = x * POS_SCALE, py = y * POS_SCALE, pz = z * POS_SCALE;
    if (facts.offset[state]) {
      // plants stand a little off the middle of their block
      const first = choice ? facts.choices[choice - 1].parts[0].first[0] : facts.first[state];
      const byHeight = facts.rules.offsetByHeight && this.options.smooth && !facts.emission[state] && facts.quads.info[first] & Q.smooth;
      const [dx, dy, dz] = facts.offsetAt(state, pad.wx + x, byHeight ? pad.wy + y : 0, pad.wz + z);
      px += Math.round(dx * POS_SCALE);
      py += Math.round(dy * POS_SCALE);
      pz += Math.round(dz * POS_SCALE);
    }
    const xy = px + py * 32768;
    if (!choice) { this.quads(pad, i, x, y, z, state, open, facts.first[state], facts.quadCount[state], xy, pz); return; }
    const c = facts.choices[choice - 1];
    this.pick(c, pad.wx + x, pad.wy + y, pad.wz + z);
    for (let p = 0; p < c.parts.length; p++) this.quads(pad, i, x, y, z, state, open, c.parts[p].first[this.picks[p]], c.parts[p].count[this.picks[p]], xy, pz);
  }

  /** The alternative of every part at a position, into {@link picks}: the version's own random choice. */
  private pick(c: Choice, x: number, y: number, z: number): void {
    const { random } = this.facts.rules, { rng } = this;
    let low = 0, hi = 0, lo = 0;
    if (random === 'hash') low = hashPositionLow(x, y, z);
    else {
      hashPosition(x, y, z);
      shiftSeed();
      if (c.multipart) { rng.setSeed(seed.hi, seed.lo); rng.nextLong(); }
      hi = seed.hi; lo = seed.lo;
    }
    for (let p = 0; p < c.parts.length; p++) {
      const part = c.parts[p];
      let n = 0;
      if (part.weights.length > 1) {
        if (random === 'hash') n = Math.abs(low + (c.multipart ? p : 0) >> 16) % part.total;
        else {
          rng.setSeed(hi, lo);
          if (random === 'int') n = rng.nextInt(part.total);
          else { rng.nextLong(); n = seed.lo === -0x80000000 ? -1 : Math.abs(seed.lo) % part.total; }
        }
      }
      let k = 0;
      while (k < part.weights.length - 1 && (n -= part.weights[k]) >= 0) k++;
      this.picks[p] = k;
    }
  }

  private quads(pad: Pad, i: number, x: number, y: number, z: number, state: number, open: number, first: number, count: number, xy: number, pz: number): void {
    const { facts, corners, bright } = this, q = facts.quads, { cell } = pad, tints = facts.tints[state];
    const smooth = this.options.smooth && !facts.emission[state], full = (facts.flags[state] & StateFlag.FullCollision) !== 0;
    const section = pad.section << 24, dip = facts.rules.slabs === 'faces' && facts.isSlab(state);
    let lit = -1;
    for (let n = first, end = first + count; n < end; n++) {
      const info = q.info[n], cull = info >> Q.cull & 7;
      if (cull !== Q.noCull && !(open >> cull & 1)) continue;
      const d = info & 7, shade = info >> Q.shade & 7, glow = info >> Q.glow & 15, front = (info & Q.flat) !== 0 && ((info & Q.outer) !== 0 || full);
      const t = (info >> Q.tint & 15) - 1, code = t >= 0 && tints && t < tints.length ? tints[t] : Tint.none;
      const color = code < 0 ? 0xffffff : code >= Tint.grass ? this.tints.color(code, x, y, z) : code;
      const pass = info >> Q.pass & 3, at = this.room(pass), out = this.out[pass], v4 = n * 4, texture = q.texture[n];
      if (!smooth || !(info & Q.smooth)) {
        const light = this.flat(pad, cull !== Q.noCull ? i + STEP[cull] : front ? i + STEP[d] : i, state, glow), rgb = scaled(color, bright[shade * 5]) | texture;
        for (let v = 0; v < 4; v++) {
          const o = at + v * 4;
          out[o] = q.xy[v4 + v] + xy | 0;
          out[o + 1] = (q.z[v4 + v] | 0) + pz | light;
          out[o + 2] = q.uv[v4 + v] | section;
          out[o + 3] = rgb;
        }
        continue;
      }
      // quads of one side share their corners (grass and its overlay)
      const key = d | (front ? 8 : 0);
      if (key !== lit) { corners.compute(cell, i, d, front, dip); lit = key; }
      const partial = info & Q.partial && (d > UP || facts.rules.weighLevel);
      for (let v = 0; v < 4; v++) {
        let sky: number, block: number, b: number;
        if (partial) {
          // a vertex between the corners mixes them
          sky = block = b = 0;
          for (let c = 0; c < 4; c++) {
            const w = q.weights[q.weightsAt[n] + v * 4 + c], sum = corners.sum[c];
            block += (sum & 63) * w; sky += (sum >> 6 & 63) * w; b += (1 - 0.2 * (sum >> 12 & 7)) * w;
          }
          block = Math.max(0, Math.min(60, Math.round(block))); sky = Math.max(0, Math.min(60, Math.round(sky)));
          b = Math.floor(Math.floor(Math.max(0, Math.min(1, b)) * 255 + 1e-3) * this.options.shades[shade]);
        } else {
          const sum = corners.sum[v];
          block = sum & 63; sky = sum >> 6 & 63; b = bright[shade * 5 + (sum >> 12 & 7)];
        }
        if (glow) { sky = Math.max(sky, glow * 4); block = Math.max(block, glow * 4); }
        const o = at + v * 4;
        out[o] = q.xy[v4 + v] + xy | 0;
        out[o + 1] = (q.z[v4 + v] | 0) + pz | sky << 15 | block << 21;
        out[o + 2] = q.uv[v4 + v] | section;
        out[o + 3] = (color === 0xffffff ? b * 0x010101 : scaled(color, b)) | texture;
      }
    }
  }

  /** Light of a face without smooth light, from the cell at `at`, in its place in the vertex. */
  private flat(pad: Pad, at: number, state: number, glow: number): number {
    let l = this.facts.rules.family === 'legacy' ? pad.cell[at] & Word.light : pad.storedLight(at);
    if (!l && this.facts.rules.slabs === 'faces' && this.facts.isSlab(state)) l = pad.cell[at - PY] & Word.light;
    if (this.ownGlow) {
      if (this.facts.flags[state] & StateFlag.Emissive) l = 15 | 15 << 6;
      l = l & ~63 | Math.max(l & 63, this.facts.emission[state]);
    }
    return Math.max(l >> 6, glow) * 4 << 15 | Math.max(l & 63, glow) * 4 << 21;
  }

  /**
   * A quad of a fluid: `p` holds four corners in the block (x, y, z), `uv` theirs in the texture; `reversed` draws
   * it from behind. `light` is a {@link Word}, `brightness` 0..1.
   */
  fluidQuad(pad: Pad, pass: number, x: number, y: number, z: number, p: ArrayLike<number>, uv: ArrayLike<number>, texture: number, color: number, brightness: number, light: number, reversed: boolean): void {
    const at = this.room(pass), out = this.out[pass], layer = this.facts.layer(texture);
    const rgb = scaled(color, Math.round(brightness * 255)) | (layer & 255) << 24;
    const lights = (light >> 6 & 63) * 4 << 15 | (light & 63) * 4 << 21 | layer >> 8 << 27;
    for (let v = 0; v < 4; v++) {
      const s = reversed ? 4 - v & 3 : v, o = at + v * 4;
      out[o] = Math.round((x + p[s * 3] + 8) * POS_SCALE) | Math.round((y + p[s * 3 + 1] + 8) * POS_SCALE) << 15;
      out[o + 1] = Math.round((z + p[s * 3 + 2] + 8) * POS_SCALE) | lights;
      out[o + 2] = Math.round(uv[s * 2] * 4064) | Math.round(uv[s * 2 + 1] * 4064) << 12 | pad.section << 24;
      out[o + 3] = rgb;
    }
  }

  /** Tint of water at a block. */
  water(x: number, y: number, z: number): number { return this.tints.color(Tint.water, x, y, z); }
}

/** A colour times a brightness 0..255, as r | g << 8 | b << 16; colours in the tables are 0xRRGGBB. */
function scaled(color: number, b: number): number {
  return Math.floor((color >> 16 & 255) * b / 255 + 0.5) | Math.floor((color >> 8 & 255) * b / 255 + 0.5) << 8 | Math.floor((color & 255) * b / 255 + 0.5) << 16;
}
