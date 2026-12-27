/**
 * Water and lava: a surface whose corners follow the cells around, sides and an underside. Heights, flow and what
 * hides a side are the game's; the three families of versions weigh the corners differently.
 */
import { StateFlag } from '../shared/data.js';
import { DOWN, DX, DZ, EAST, NORTH, PX, PY, PZ, SOUTH, STEP, UP, WEST } from './geometry.js';
import type { Mesher } from './mesher.js';
import { brighter, type Pad } from './pad.js';
import { VOID, Word, type Rules, type States } from './states.js';

/** Fluids lie this much inside their block, so that they do not flicker against what they touch. */
const INSET = 0.001;
/** Height of a full cell of fluid without the same above it. */
const FULL = 8 / 9;

/** Blocks that show the overlay texture on water behind them: glass and the like, and leaves. */
const TRANSPARENT = /(^|_)glass$|^(frosted_)?ice$|^(slime|honey)(_block)?$|_grate$/;

/** The sides, each with the ends (x, z) of its upper edge in the order that makes the quad look outwards. */
const SIDES = [NORTH, SOUTH, WEST, EAST];
const LEFT = [[0, 0], [1, 1], [0, 1], [1, 0]], RIGHT = [[1, 0], [0, 1], [0, 0], [1, 1]];

export class FluidMesher {
  private readonly rules: Rules;
  /** By block: shows the overlay on water behind it; is solid but lets fluids flow on. */
  private readonly overlay: Uint8Array;
  private readonly soft: Uint8Array;
  // heights of the four corners by x + 2 z, and one quad under construction
  private readonly heights = new Float64Array(4);
  private readonly p = new Float64Array(12);
  private readonly uv = new Float64Array(8);

  constructor(private readonly facts: States, private readonly out: Mesher) {
    this.soft = Uint8Array.from(facts.data.blocks, b => (/^((cob)?web|bamboo_sapling)$/.test(b.name) ? 1 : 0));
    const rule = (this.rules = facts.rules).overlay;
    this.overlay = Uint8Array.from(facts.data.blocks, (b) => {
      if (rule === 'none') return 0;
      if (rule === 'glass') return b.name === 'glass' || b.name === 'stained_glass' ? 1 : 0;
      return TRANSPARENT.test(b.name) || /(^|_)leaves$/.test(b.name) ? 1 : 0;
    });
  }

  draw(pad: Pad, i: number, x: number, y: number, z: number, state: number): void {
    const { facts, rules, heights: h } = this, { states } = pad, kind = facts.fluid[state] >> 5, water = kind === 1;
    const textures = water ? facts.data.fluids.water : facts.data.fluids.lava, pass = water ? 2 : 0;
    const legacy = rules.fluid === 'legacy', shades = this.out.options.shades;
    const up = !this.same(states[i + PY], kind);
    const down = this.open(state, states[i - PY], DOWN, kind) && !facts.coversUpTo(states[i - PY], UP, 1);
    let sides = 0;
    for (const d of SIDES) if (this.open(state, states[i + STEP[d]], d, kind)) sides |= 1 << d;
    if (!up && !down && !sides) return;
    this.surface(states, i, kind);
    const tint = water ? this.out.water(x, y, z) : 0xffffff;
    const own = this.light(pad, i), bottom = down && !legacy ? INSET : 0;

    const roof = !legacy && Math.min(h[0], h[1], h[2], h[3]) >= 1 && facts.coversUpTo(states[i + PY], DOWN, 1);
    if (up && !roof) {
      for (let c = 0; c < 4; c++) h[c] -= INSET;
      this.top(states, i, state, kind);
      const texture = this.flowing ? textures.flow : textures.still;
      this.out.fluidQuad(pad, pass, x, y, z, this.p, this.uv, texture, tint, shades[UP], own, false);
      if (this.seenFromBelow(states, i + PY, kind)) this.out.fluidQuad(pad, pass, x, y, z, this.p, this.uv, texture, tint, shades[UP], own, true);
    }
    if (down) {
      this.corners(0, bottom, 0, 1, bottom, 0, 1, bottom, 1, 0, bottom, 1);
      this.uvs(0, 0, 1, 0, 1, 1, 0, 1);
      this.out.fluidQuad(pad, pass, x, y, z, this.p, this.uv, textures.still, rules.fluidBottomTint ? tint : 0xffffff, shades[DOWN], this.light(pad, i - PY), false);
    }
    for (let s = 0; s < 4; s++) {
      const d = SIDES[s];
      if (!(sides >> d & 1)) continue;
      const [x0, z0] = LEFT[s], [x1, z1] = RIGHT[s], a = h[x0 + 2 * z0], b = h[x1 + 2 * z1], front = states[i + STEP[d]];
      if (facts.coversUpTo(front, d ^ 1, Math.max(a, b))) continue;
      const overlay = textures.overlay !== undefined && front > 1 && this.overlay[facts.block[front]] === 1;
      const inX = -DX[d] * INSET, inZ = -DZ[d] * INSET;
      this.corners(x0 + inX, a, z0 + inZ, x1 + inX, b, z1 + inZ, x1 + inX, bottom, z1 + inZ, x0 + inX, bottom, z0 + inZ);
      this.uvs(0, (1 - a) / 2, 0.5, (1 - b) / 2, 0.5, 0.5, 0, 0.5);
      const light = rules.fluidSideOutside ? this.light(pad, i + STEP[d]) : own, texture = overlay ? textures.overlay! : textures.flow;
      const brightness = shades[UP] * shades[d];
      this.out.fluidQuad(pad, pass, x, y, z, this.p, this.uv, texture, tint, brightness, light, false);
      if (!overlay) this.out.fluidQuad(pad, pass, x, y, z, this.p, this.uv, texture, tint, brightness, light, true);
    }
  }

  private same(state: number, kind: number): boolean { return this.facts.fluid[state] >> 5 === kind; }

  /** The side is drawn unless the same fluid goes on there or the block the fluid stands in closes it itself. */
  private open(state: number, front: number, d: number, kind: number): boolean {
    return !this.same(front, kind) && !this.facts.coversUpTo(state, d, 1);
  }

  /** Stops fluids and does not count as empty beside one. */
  private isSolid(state: number): boolean {
    return (this.facts.flags[state] & StateFlag.Solid) !== 0;
  }

  /** Solid, and fluids do not run over its edge either: all but two soft ones. */
  private isDam(state: number): boolean { return this.isSolid(state) && !(state > VOID && this.soft[this.facts.block[state]]); }

  /** The brighter of a cell and the one above it. */
  private light(pad: Pad, i: number): number { return brighter(pad.cell[i], pad.cell[i + PY]); }

  /** Fills {@link heights}. */
  private surface(states: Uint16Array, i: number, kind: number): void {
    const h = this.heights;
    if (this.rules.fluid !== 'modern') {
      for (let c = 0; c < 4; c++) h[c] = this.cornerOfFour(states, i + (c & 1) * PX + (c >> 1) * PZ, kind);
      return;
    }
    const self = this.height(states, i, kind);
    if (self >= 1) { h.fill(1); return; }
    const north = this.height(states, i - PZ, kind), south = this.height(states, i + PZ, kind), west = this.height(states, i - PX, kind), east = this.height(states, i + PX, kind);
    h[0] = this.mean(states, i - PX - PZ, kind, self, north, west);
    h[1] = this.mean(states, i + PX - PZ, kind, self, north, east);
    h[2] = this.mean(states, i - PX + PZ, kind, self, south, west);
    h[3] = this.mean(states, i + PX + PZ, kind, self, south, east);
  }

  /** Height of the fluid in a cell: 1 below more of it, 0 where there is none, -1 in a solid block. */
  private height(states: Uint16Array, i: number, kind: number): number {
    const s = states[i];
    if (this.same(s, kind)) return this.same(states[i + PY], kind) ? 1 : (this.facts.fluid[s] & 15) / 9;
    return this.isSolid(s) ? -1 : 0;
  }

  /** 26.x: a corner from the cell, its two neighbours there and, if one of them has any fluid, the cell between them. */
  private mean(states: Uint16Array, corner: number, kind: number, self: number, a: number, b: number): number {
    if (a >= 1 || b >= 1) return 1;
    let sum = 0, weight = 0;
    const add = (h: number): void => { if (h >= 0.8) { sum += h * 10; weight += 10; } else if (h >= 0) { sum += h; weight++; } };
    if (a > 0 || b > 0) {
      const c = this.height(states, corner, kind);
      if (c >= 1) return 1;
      add(c);
    }
    add(self); add(a); add(b);
    return sum / weight;
  }

  /** Before 26.x: the corner at the low x and z of a cell, from the four cells around it. */
  private cornerOfFour(states: Uint16Array, i: number, kind: number): number {
    const source = this.rules.fluid === 'legacy' ? 11 : 10;
    let sum = 0, weight = 0;
    for (const at of [i, i - PX, i - PZ, i - PX - PZ]) {
      if (this.same(states[at + PY], kind)) return 1;
      const s = states[at];
      if (this.same(s, kind)) {
        const amount = this.facts.fluid[s] & 15, w = amount === 8 ? source : 1;
        sum += amount / 9 * w; weight += w;
      } else if (!this.isSolid(s)) weight++;
    }
    return sum / weight;
  }

  private flowing = false;

  /** The surface with its texture, turned to where the fluid flows; still fluid has the still texture. */
  private top(states: Uint16Array, i: number, state: number, kind: number): void {
    const h = this.heights;
    this.corners(0, h[0], 0, 0, h[2], 1, 1, h[3], 1, 1, h[1], 0);
    let fx = 0, fz = 0;
    const own = (this.facts.fluid[state] & 15) / 9;
    for (const d of SIDES) {
      const at = i + STEP[d], n = this.facts.fluid[states[at]];
      if (n && n >> 5 !== kind) continue;
      let drop = 0;
      if (n) drop = own - (n & 15) / 9;
      else if (!this.isDam(states[at])) {
        // over an edge
        const below = this.facts.fluid[states[at - PY]];
        if (below >> 5 === kind) drop = own - (below & 15) / 9 + FULL;
      }
      fx += DX[d] * drop; fz += DZ[d] * drop;
    }
    this.flowing = Math.abs(fx) > 1e-6 || Math.abs(fz) > 1e-6;
    if (!this.flowing) { this.uvs(0, 0, 0, 1, 1, 1, 1, 0); return; }
    const angle = Math.atan2(fz, fx) - Math.PI / 2, s = Math.sin(angle) / 4, c = Math.cos(angle) / 4;
    this.uvs(0.5 - c - s, 0.5 - c + s, 0.5 - c + s, 0.5 + c + s, 0.5 + c + s, 0.5 + c - s, 0.5 + c - s, 0.5 - c - s);
  }

  /** Something in the layer above lets one look at the surface from below. */
  private seenFromBelow(states: Uint16Array, above: number, kind: number): boolean {
    for (let dz = -PZ; dz <= PZ; dz += PZ) for (let dx = -PX; dx <= PX; dx += PX) {
      const s = states[above + dz + dx];
      if (!this.same(s, kind) && !(this.facts.word[s] & Word.opaque)) return true;
    }
    return false;
  }

  private corners(...v: number[]): void { this.p.set(v); }
  private uvs(...v: number[]): void { this.uv.set(v); }
}
