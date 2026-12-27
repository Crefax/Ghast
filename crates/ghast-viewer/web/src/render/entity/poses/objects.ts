/** Things that do not live: boats, bells, books, chests, heads on the ground, projectiles. */
import { DEG, PI, cos, mix, sin, type PoseOf } from './kit.js';

/** How an end crystal floats, blocks: -1.4 to -0.6. */
export const crystalHeight = (age: number): number => { const k = sin(age * 0.2) / 2 + 0.5; return (k * k + k) * 0.4 - 1.4; };

const boat: PoseOf = (r) => {
  const paddles = [r.joint('left_paddle'), r.joint('right_paddle')];
  return (v) => {
    paddles.forEach((j, side) => {
      const t = side ? v.paddleRight : v.paddleLeft;
      j.rx = mix((sin(-t) + 1) / 2, -PI / 3, -PI / 12);
      j.ry = mix((sin(1 - t) + 1) / 2, -PI / 4, PI / 4);
      if (side) j.ry = PI - j.ry;
    });
  };
};

const bell: PoseOf = (r) => {
  const j = r.joint('bell_body');
  return (v) => {
    const a = v.ringSide < 0 ? 0 : sin(v.ring / PI) / (4 + v.ring / 3);
    // sides: 2 north, 3 south, 4 west, 5 east
    j.rx = v.ringSide === 2 ? -a : v.ringSide === 3 ? a : 0;
    j.rz = v.ringSide === 5 ? -a : v.ringSide === 4 ? a : 0;
  };
};

const book: PoseOf = (r) => {
  const [leftLid, rightLid, left, right, flip1, flip2] = ['left_lid', 'right_lid', 'left_pages', 'right_pages', 'flip_page1', 'flip_page2'].map((n) => r.joint(n));
  return (v) => {
    const a = (sin(v.age * 0.02) * 0.1 + 1.25) * v.open;
    leftLid.ry = PI + a; rightLid.ry = -a; left.ry = a; right.ry = -a;
    flip1.ry = a - a * 2 * v.flip1; flip2.ry = a - a * 2 * v.flip2;
    left.x = right.x = flip1.x = flip2.x = sin(a);
  };
};

const chest: PoseOf = (r) => {
  const lid = r.joint('lid'), lock = r.joint('lock');
  return (v) => { lid.rx = lock.rx = -v.open * PI / 2; };
};

/** Shulker boxes: the lid rises half a block and turns by three quarters. */
const shulkerBox: PoseOf = (r) => {
  const lid = r.joint('lid');
  return (v) => { lid.x = lid.z = 0; lid.y = 24 - v.open * 8; lid.ry = v.open * 270 * DEG; };
};

const endCrystal: PoseOf = (r) => {
  const [base, outer, inner, cube] = ['base', 'outer_glass', 'inner_glass', 'cube'].map((n) => r.joint(n)), nested = r.has('inner_glass');
  return (v) => {
    base.visible = v.bottom;
    const spin = v.age * 3 * DEG;
    outer.y += crystalHeight(v.age) * 16 / 2;
    // each glass stands on its edge (60° about the diagonal) and turns; the outer one turns first
    outer.turn('y', spin); tilt(outer);
    if (nested) for (const j of [inner, cube]) { tilt(j); j.turn('y', spin); }
  };
};
/** 60° about (1, 0, 1). */
const tilt = (j: { turn(axes: string, ...a: number[]): void }): void => j.turn('yxy', -PI / 4, PI / 3, PI / 4);

const skull: PoseOf = (r) => { const j = r.joint('head'), hat = r.joint('hat'); return (v) => { j.ry = v.headY; j.rx = v.headX; if (hat.parent !== j.index) hat.copy(j); }; };
const dragonHead: PoseOf = (r) => {
  const head = r.joint('head'), jaw = r.joint('jaw');
  return (v) => { jaw.rx = (sin(v.pos * PI * 0.2) + 1) * 0.2; head.ry = v.headY; head.rx = v.headX; };
};
const piglinHead: PoseOf = (r) => {
  const head = r.joint('head'), left = r.joint('left_ear'), right = r.joint('right_ear');
  return (v) => {
    head.ry = v.headY; head.rx = v.headX;
    left.rz = -(cos(v.pos * PI * 0.24) + 2.5) * 0.2; right.rz = (cos(v.pos * PI * 0.2) + 2.5) * 0.2;
  };
};

const flag: PoseOf = (r) => {
  const j = r.joint('flag'), whole = !r.has('flag'), pole = r.joint('pole'), bar = r.joint('bar');
  return (v) => { (whole ? r.root : j).rx = (-0.0125 + 0.01 * cos(PI * 2 * v.wave)) * PI; pole.visible = bar.visible = !v.sitting; };
};

const arrow: PoseOf = (r) => (v) => { if (v.tremble > 0) r.root.rz -= sin(v.tremble * 3) * v.tremble * DEG; };
const looking = (part: string): PoseOf => (r) => { const j = r.joint(part); return (v) => { j.ry = v.headY; j.rx = v.headX; }; };
const windCharge: PoseOf = (r) => { const core = r.joint('wind_charge'), wind = r.joint('wind'); return (v) => { wind.ry = v.age * 16 * DEG; core.ry = -wind.ry; }; };

/** An evoker's fangs come out of the ground, snap and sink. */
const fangs: PoseOf = (r) => {
  const upper = r.joint('upper_jaw'), lower = r.joint('lower_jaw'), base = r.joint('base');
  // (before 26.x the jaws do not hang on the base)
  const sinking = upper.parent === base.index ? [base] : [base, upper, lower];
  return (v) => {
    const t = v.bite, shut = 1 - Math.min(t * 2, 1) ** 3, size = t > 0.9 ? (1 - t) / 0.1 : 1;
    upper.rz = PI - shut * 0.35 * PI; lower.rz = PI + shut * 0.35 * PI;
    for (const j of sinking) j.y -= (t + sin(t * 2.7)) * 7.2;
    r.root.y = 24 - 20 * size; r.root.scale(size);
  };
};

const still: PoseOf = () => () => {};
/** The statue of a copper golem stands on its feet by itself. */
const statue: PoseOf = (r) => () => { r.root.y = 0; r.root.rz = PI; };

export const OBJECTS: Record<string, PoseOf> = {
  abstract_boat: boat, boat, raft: boat, bell, book, chest, shulker_box: shulkerBox, end_crystal: endCrystal, skull, skull_model_base: skull, dragon_head: dragonHead,
  piglin_head: piglinHead, banner_flag: flag, arrow, shulker_bullet: looking('main'), wind_charge: windCharge, evoker_fangs: fangs,
  static: still, minecart: still, leash_knot: still, llama_spit: still, cushion: still, trident: still, bee_stinger: still, copper_golem_statue: statue,
};
