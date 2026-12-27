/**
 * Where a living thing's model stands and how it lies: the matrix from the model's pixels (y down) to blocks around the
 * camera. Most only turn with the body; some swim on their belly, hang, roll or fall over.
 */
import type { Being } from './being.js';
import { copy, identity, rotateX, rotateY, rotateZ, scale, translate } from './m34.js';
import type { Mat34 } from './rig.js';
import type { View } from './view.js';

const { PI, sin, cos, abs, min, max, floor } = Math, DEG = PI / 180;
/** Models stand on their feet at this height, blocks. */
export const FEET = 1.501;

const mix = (k: number, a: number, b: number): number => a + (b - a) * k;

/** How far a dead thing has fallen, 0..1. */
export const fallen = (death: number): number => min(1, Math.sqrt(max(0, (death - 1) / 20 * 1.6)));

/** Shivers: cold in powder snow, a zombie turning into something else. */
function shivers(b: Being): boolean {
  const { meta } = b;
  return (typeof meta.ticks_frozen === 'number' && meta.ticks_frozen >= 140) || meta.drowned_conversion === true || meta.converting === true || meta.stray_conversion === true
    || (b.kin === 'strider' && meta.suffocating === true);
}

/** The turns every living thing has. `flip`: how far it falls, degrees. */
function turn(m: Mat34, b: Being, v: View, flip: number): void {
  // a shulker is made looking the other way
  const body = v.bodyYaw + (b.kin === 'shulker' ? PI : 0) + (shivers(b) ? cos(floor(v.age) * 3.25) * PI * 0.4 * DEG : 0);
  if (!v.sleeping) rotateY(m, PI - body);
  if (b.death > 0) { rotateZ(m, fallen(b.death + (v.age % 1)) * flip * DEG); return; }
  if (b.is('spin_attack')) { rotateX(m, -PI / 2 - v.headX); rotateY(m, v.age * -75 * DEG); return; }
  if (v.sleeping) {
    // the bed says which way it lies; until that is known the way it looked
    rotateY(m, b.bed ?? body); rotateZ(m, flip * DEG); rotateY(m, 270 * DEG);
  } else if (b.upsideDown) { translate(m, 0, (b.height + 0.1) / b.scale, 0); rotateZ(m, PI); }
}

/** A panda's roll: head over heels in 32 ticks. */
function tumble(m: Mat34, v: View): void {
  const t = v.rolling, step = floor(t), quarter = floor(step / 8), y = v.baby ? 0.3 : 0.8;
  if (step >= 32) return;
  const at = (s: number): number => 90 * quarter + 90 * (s - quarter * 8) / 7;
  const angle = step + 1 < (quarter + 1) * 8 ? mix(t - step, at(step), at(step + 1)) : at(step);
  const lift = quarter === 0 ? (y + 0.2) * angle / 90 : quarter === 1 ? y + 0.2 + (y - 0.2) * (angle - 90) / 90 : quarter === 2 ? y + y * (270 - angle) / 90 : y * (360 - angle) / 90;
  translate(m, 0, lift, 0); rotateX(m, -angle * DEG);
}

/** What single kinds do after (or instead of) the common turns. */
function own(m: Mat34, b: Being, v: View, flip: number): void {
  switch (b.kin) {
    case 'shulker': {
      turn(m, b, v, flip);
      // it sticks to a face: 0 stands on it, 1 hangs from it, the others stick out
      const side = SIDES[String(b.meta.attach_face ?? 0).replace(/^minecraft:/, '')] ?? Number(b.meta.attach_face ?? 0);
      translate(m, 0, 0.5, 0);
      if (side === 1) rotateX(m, PI);
      else if (side > 1) { rotateX(m, PI / 2); rotateZ(m, [0, PI, -PI / 2, PI / 2][side - 2]); }
      translate(m, 0, -0.5, 0);
      return;
    }
    case 'squid': case 'glow_squid':
      translate(m, 0, v.baby ? 0.25 : 0.5, 0); rotateY(m, PI - v.bodyYaw); rotateX(m, v.tilt); rotateY(m, v.spinBody); translate(m, 0, v.baby ? -0.6 : -1.2, 0);
      return;
    case 'armor_stand': rotateY(m, PI - v.bodyYaw); if (b.wobble < 5) rotateY(m, sin(b.wobble / 1.5 * PI) * 3 * DEG); return;
    case 'pufferfish': translate(m, 0, cos(v.age * 0.05) * 0.08, 0); break;
  }
  turn(m, b, v, flip);
  switch (b.kin) {
    case 'cat':
      if (v.lie > 0) { translate(m, 0.4 * v.lie, 0.15 * v.lie, 0.1 * v.lie); rotateZ(m, v.lie * PI / 2); }
      break;
    case 'fox': if (v.pouncing || v.stuck) rotateX(m, -v.headX); break;
    case 'iron_golem':
      if (v.speed >= 0.01) rotateZ(m, 6.5 * DEG * (abs((v.pos + 6) % 13 - 6.5) - 3.25) / 3.25);
      break;
    case 'phantom': rotateX(m, v.headX); break;
    case 'cod': case 'tropical_fish':
      rotateY(m, 4.3 * DEG * sin(0.6 * v.age));
      if (!v.inWater) { translate(m, b.kin === 'cod' ? 0.1 : 0.2, 0.1, b.kin === 'cod' ? -0.1 : 0); rotateZ(m, PI / 2); }
      break;
    case 'salmon':
      rotateY(m, (v.inWater ? 1 : 1.3) * 4.3 * DEG * sin((v.inWater ? 1 : 1.7) * 0.6 * v.age));
      if (!v.inWater) { translate(m, 0.2, 0.1, 0); rotateZ(m, PI / 2); }
      break;
    case 'panda':
      if (v.rolling > 0) tumble(m, v);
      if (v.sit > 0) {
        translate(m, 0, 0.8 * v.sit, 0); rotateX(m, v.headX + PI / 2 * v.sit); translate(m, 0, -v.sit, 0);
        if (v.scared) { rotateY(m, cos(v.age * 1.25) * PI * 0.05 * DEG); if (v.baby) translate(m, 0, 0.8, 0.55); }
      }
      if (v.onBack > 0) { translate(m, 0, (v.baby ? 0.5 : 1.3) * v.onBack, 0); rotateX(m, v.headX + PI * v.onBack); }
      break;
    case 'drowned':
      if (v.swim > 0) { const h = b.height / 2 / b.scale; translate(m, 0, h, 0); rotateX(m, v.swim * (-10 * DEG - v.headX)); translate(m, 0, -h, 0); }
      break;
  }
  if (!b.player) return;
  if (v.gliding) {
    if (!b.is('spin_attack')) rotateX(m, min(1, v.glideTicks ** 2 / 100) * (-PI / 2 - v.headX));
    // it leans into a curve: the angle between where it looks and where it flies
    const lx = -sin(v.bodyYaw + v.headY), lz = cos(v.bodyYaw + v.headY), l = Math.hypot(b.vx, b.vz);
    if (l > 0.003 && cos(v.headX) ** 2 > 1e-5) rotateY(m, Math.sign(b.vx * lz - b.vz * lx) * Math.acos(min(1, abs((b.vx * lx + b.vz * lz) / l))));
  } else if (v.swim > 0) {
    rotateX(m, v.swim * (-PI / 2 - (v.inWater ? v.headX : 0)));
    if (b.is('swimming')) translate(m, 0, -1, 0.3);
  }
}
const SIDES: Record<string, number> = { down: 0, up: 1, north: 2, south: 3, west: 4, east: 5 };

/** Sizes that change: slimes, a creeper about to burst, phantoms, a wither being born. */
function size(m: Mat34, b: Being, v: View, k: number): void {
  if (k !== 1) scale(m, k);
  switch (b.kin) {
    case 'slime': case 'magma_cube': case 'sulfur_cube': {
      const n = b.size;
      const w = 1 / (v.squish / (n * 0.5 + 1) + 1);
      scale(m, w * n, n / w, w * n);
      // (the data's size is the grown one's, half of the young one's)
      if (b.kin === 'sulfur_cube' && v.baby) scale(m, 2);
      if (b.kin === 'sulfur_cube') translate(m, 0, (v.baby ? 1.24 : 0.98) - (b.invisible ? 0 : 1 / 16), 0);
      break;
    }
    case 'creeper': {
      const s = max(0, min(1, v.swell)) ** 4, wobble = 1 + sin(v.swell * 100) * v.swell * 0.01;
      scale(m, (1 + s * 0.4) * wobble, (1 + s * 0.1) / wobble, (1 + s * 0.4) * wobble);
      break;
    }
    case 'phantom': scale(m, 1 + 0.15 * b.size); translate(m, 0, 1.3125, 0.1875); break;
    case 'wither': { const t = Number(b.meta.inv ?? 0); if (t > 0) scale(m, 1 - t / 220 * 0.25); break; }
  }
}

/** `x, y, z`: its feet against the camera, or in the space of `outer`. */
export function place(m: Mat34, b: Being, v: View, x: number, y: number, z: number, outer?: Mat34): Mat34 {
  if (outer) copy(m, outer); else identity(m);
  const { look } = b, whole = b.scale;
  // a sneaking player stands lower (1.8.9: only the others do)
  translate(m, x, y - (b.player && v.crouching ? 0.125 * whole : 0), z);
  if (v.sleeping && b.bed !== undefined) { const d = (b.standingEyes - 0.1) * whole; translate(m, cos(b.bed) * d, 0, -sin(b.bed) * d); }
  if (b.kin === 'ender_dragon') return dragon(m, b, v);
  scale(m, whole);
  own(m, b, v, look?.flip ?? 90);
  scale(m, -1, -1, 1);
  size(m, b, v, look?.scale ?? 1);
  translate(m, 0, -FEET, 0);
  return scale(m, 1 / 16);
}

/** The dragon turns with the way it flew a moment ago. */
function dragon(m: Mat34, b: Being, v: View): Mat34 {
  const t = v.trail;
  rotateY(m, -(t ? t(7)[1] : v.bodyYaw));
  if (t) rotateX(m, (t(5)[0] - t(10)[0]) * 10 * DEG);
  translate(m, 0, 0, 1);
  scale(m, -1, -1, 1);
  translate(m, 0, -FEET, 0);
  return scale(m, 1 / 16);
}
