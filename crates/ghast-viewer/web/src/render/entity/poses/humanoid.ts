/** Everything on two legs with a human's joints: players, zombies, skeletons, piglins, illagers, endermen, armour stands. */
import type { Joint, Rig } from '../rig.js';
import type { ArmPose, View } from '../view.js';
import { spearArm, spearBlow } from './spear.js';
import { DEG, PI, STEP, clamp, cos, covers, look, mix, mixAngle, sin, sqrt, type PoseOf } from './kit.js';

/** The joints every one of them has. */
export interface Body { head: Joint; body: Joint; rightArm: Joint; leftArm: Joint; rightLeg: Joint; leftLeg: Joint }
export const bodyOf = (r: Rig): Body => ({
  head: r.joint('head'), body: r.joint('body'), rightArm: r.joint('right_arm'), leftArm: r.joint('left_arm'), rightLeg: r.joint('right_leg'), leftLeg: r.joint('left_leg'),
});

const COVERS = [
  ['hat', 'head'], ['jacket', 'body'], ['right_sleeve', 'right_arm'], ['left_sleeve', 'left_arm'], ['right_pants', 'right_leg'], ['left_pants', 'left_leg'],
] as const;

/** Poses that take both arms, and those that leave the other arm nothing to do. */
const BOTH_HANDS = new Set<ArmPose>(['bow', 'crossbow_charge', 'crossbow_hold']);
const RULES_BOTH = new Set<ArmPose>(['bow', 'crossbow_charge', 'crossbow_hold', 'trident']);

/** Arms that never quite rest. */
export function sway(arm: Joint, age: number, side: number): void {
  arm.rz += side * (cos(age * 0.09) * 0.05 + 0.05);
  arm.rx += side * sin(age * 0.067) * 0.05;
}

export function crossbowHold(b: Pick<Body, 'head' | 'rightArm' | 'leftArm'>, right: boolean): void {
  const hold = right ? b.rightArm : b.leftArm, other = right ? b.leftArm : b.rightArm, side = right ? 1 : -1;
  hold.ry = -0.3 * side + b.head.ry; other.ry = 0.6 * side + b.head.ry;
  hold.rx = -PI / 2 + b.head.rx + 0.1; other.rx = -1.5 + b.head.rx;
}

export function crossbowCharge(b: Pick<Body, 'rightArm' | 'leftArm'>, v: View, right: boolean): void {
  const hold = right ? b.rightArm : b.leftArm, pull = right ? b.leftArm : b.rightArm, side = right ? 1 : -1;
  const k = clamp(v.useTicks, 0, v.crossbowTicks) / v.crossbowTicks;
  hold.ry = -0.8 * side; hold.rx = -0.97079635;
  pull.ry = mix(k, 0.4, 0.85) * side; pull.rx = mix(k, hold.rx, -PI / 2);
}

/** One arm with what it holds. `side`: 1 the right one. */
function pose(kind: ArmPose, b: Body, v: View, side: 1 | -1): void {
  const arm = side > 0 ? b.rightArm : b.leftArm, { head } = b;
  switch (kind) {
    case 'empty': arm.ry = 0; break;
    case 'item': arm.rx = arm.rx * 0.5 - PI / 10; arm.ry = 0; break;
    case 'brush': arm.rx = arm.rx * 0.5 - PI / 5; arm.ry = 0; break;
    case 'trident': arm.rx = arm.rx * 0.5 - PI; arm.ry = 0; break;
    case 'block':
      arm.rx = arm.rx * 0.5 - 0.9424779 + clamp(head.rx, -PI * 4 / 9, 0.43633232);
      arm.ry = -side * PI / 6 + clamp(head.ry, -PI / 6, PI / 6);
      break;
    case 'bow':
      b.rightArm.ry = -0.1 + head.ry - (side < 0 ? 0.4 : 0);
      b.leftArm.ry = 0.1 + head.ry + (side > 0 ? 0.4 : 0);
      b.rightArm.rx = b.leftArm.rx = -PI / 2 + head.rx;
      break;
    case 'crossbow_charge': crossbowCharge(b, v, side > 0); break;
    case 'crossbow_hold': crossbowHold(b, side > 0); break;
    case 'spyglass':
      arm.rx = clamp(head.rx - 1.9198622 - (v.crouching ? PI / 12 : 0), -2.4, 3.3);
      arm.ry = head.ry - side * PI / 12;
      break;
    case 'horn':
      arm.rx = clamp(head.rx, -1.2, 1.2) - 1.4835298;
      arm.ry = head.ry - side * PI / 6;
      break;
    case 'spear': spearArm(arm, head, v, side); break;
  }
}

/** The blow: the body turns, the shoulders with it, and the arm comes down. */
export function strike(b: Body, v: View): void {
  const { swing: t } = v;
  if (t <= 0) return;
  const { body, head, rightArm, leftArm } = b, arm = v.swingLeft ? leftArm : rightArm, reach = 5 * v.ageScale;
  body.ry = sin(sqrt(t) * PI * 2) * 0.2 * (v.swingLeft ? -1 : 1);
  rightArm.z = sin(body.ry) * reach; rightArm.x = -cos(body.ry) * reach;
  leftArm.z = -sin(body.ry) * reach; leftArm.x = cos(body.ry) * reach;
  rightArm.ry += body.ry; leftArm.ry += body.ry; leftArm.rx += body.ry;
  if (v.stab) { spearBlow(b, t, arm); return; }
  const down = sin((1 - (1 - t) ** 4) * PI);
  arm.rx -= down * 1.2 + sin(t * PI) * -(head.rx - 0.7) * 0.75;
  arm.ry += body.ry * 2;
  arm.rz += sin(t * PI) * -0.4;
}

/** The six parts of a swimmer's stroke, 26 of the walk's units long. */
const reach = (x: number): number => (-65 * x + x * x) / (-65 * 14 + 14 * 14);

function crawl(b: Body, v: View): void {
  const { swim } = v, t = ((v.pos % 26) + 26) % 26;
  if (!v.gliding) b.head.rx = mixAngle(swim, b.head.rx, -PI / 4);
  if (!v.using) {
    let x = 0, open = PI;
    if (t < 14) open = PI + 1.8707964 * reach(t);
    else if (t < 22) { const k = (t - 14) / 8; x = PI / 2 * k; open = 5.012389 - 1.8707964 * k; }
    else x = PI / 2 * (1 - (t - 22) / 4);
    for (const [arm, side, kind] of [[b.leftArm, -1, v.left], [b.rightArm, 1, v.right]] as const) {
      // the arm that strikes or holds a spear does not swim
      const k = kind === 'spear' || (v.swing > 0 && (v.swingLeft ? -1 : 1) === side) ? 0 : swim;
      const turn = side > 0 ? mix : mixAngle;
      arm.rx = turn(k, arm.rx, x);
      arm.ry = turn(k, arm.ry, PI);
      arm.rz = turn(k, arm.rz, side > 0 ? 2 * PI - open : open);
    }
  }
  b.leftLeg.rx = mix(swim, b.leftLeg.rx, 0.3 * cos(v.pos / 3 + PI));
  b.rightLeg.rx = mix(swim, b.rightLeg.rx, 0.3 * cos(v.pos / 3));
}

/** What a kind of humanoid does differently: `blow` in the place of the usual one, `swimming` in that of the usual stroke. */
interface Ways { blow?: (b: Body, v: View) => void; swimming?: (b: Body, v: View) => void }

export function stand(b: Body, v: View, ways: Ways = {}): void {
  const { head, body, rightArm, leftArm, rightLeg, leftLeg } = b, slow = v.glideSlow;
  look(head, v);
  if (v.gliding) head.rx = -PI / 4;
  const step = cos(v.pos * STEP) * v.speed / slow;
  rightArm.rx = -step; leftArm.rx = step;
  rightLeg.rx = step * 1.4; leftLeg.rx = -step * 1.4;
  rightLeg.ry = rightLeg.rz = 0.005; leftLeg.ry = leftLeg.rz = -0.005;
  if (v.riding) {
    rightArm.rx -= PI / 5; leftArm.rx -= PI / 5;
    rightLeg.rx = leftLeg.rx = -1.4137167;
    rightLeg.ry = PI / 10; leftLeg.ry = -PI / 10;
    rightLeg.rz = 0.07853982; leftLeg.rz = -0.07853982;
  }
  // the arm that counts comes first, and may settle the other's pose too
  const off = v.leftHanded ? v.right : v.left;
  const leftFirst = v.using ? v.useLeft : (BOTH_HANDS.has(off) ? v.leftHanded : !v.leftHanded);
  if (leftFirst) { pose(v.left, b, v, -1); if (!RULES_BOTH.has(v.left)) pose(v.right, b, v, 1); }
  else { pose(v.right, b, v, 1); if (!RULES_BOTH.has(v.right)) pose(v.left, b, v, -1); }
  (ways.blow ?? strike)(b, v);
  if (v.crouching) {
    body.rx = 0.5;
    rightArm.rx += 0.4; leftArm.rx += 0.4;
    rightLeg.z += 4; leftLeg.z += 4;
    head.y += 4.2; body.y += 3.2; leftArm.y += 3.2; rightArm.y += 3.2;
  }
  if (v.right !== 'spyglass') sway(rightArm, v.age, 1);
  if (v.left !== 'spyglass') sway(leftArm, v.age, -1);
  if (v.swim > 0) (ways.swimming ?? crawl)(b, v);
}

const upright = (ways: Ways = {}): PoseOf => (r) => { const b = bodyOf(r), cover = covers(r, COVERS); return (v) => { stand(b, v, ways); cover(); }; };

/** The arms of the undead, stretched out: higher while they hunt. */
export function deadArms(b: Pick<Body, 'rightArm' | 'leftArm'>, v: View, hunting: boolean): void {
  if (v.right === 'spear' || v.left === 'spear') return;
  // a small one with something in its hand lets them hang
  const raised = !v.baby || !v.rightItem, side = raised ? 1 : -1, { swing } = v;
  const drop = !raised ? 0 : v.era < 9 ? -PI / 2 : -PI / (hunting ? 1.5 : 2.25);
  const a = side * sin(swing * PI), down = sin((1 - (1 - swing) ** 2) * PI);
  const x = drop + a * 1.2 - down * 0.4, y = side * (0.1 - a * 0.6);
  if (v.right !== 'trident') { b.rightArm.rx = x; b.rightArm.ry = -y; b.rightArm.rz = 0; }
  if (v.left !== 'trident') { b.leftArm.rx = x; b.leftArm.ry = y; b.leftArm.rz = 0; }
}

const undead: Ways = { blow: (b, v) => { strike(b, v); deadArms(b, v, v.aggressive); } };

/** The drowned swim with their arms stretched out. */
const drowned: Ways = {
  blow: undead.blow,
  swimming: (b, v) => {
    const k = v.swim, wave = k * sin(0.1 * v.age);
    b.rightArm.rx = mixAngle(k, b.rightArm.rx, -PI * 4 / 5) + 0.35 * wave;
    b.leftArm.rx = mixAngle(k, b.leftArm.rx, -PI * 4 / 5) - 0.35 * wave;
    b.rightArm.rz = mixAngle(k, b.rightArm.rz, -0.15);
    b.leftArm.rz = mixAngle(k, b.leftArm.rz, 0.15);
    b.leftLeg.rx -= 0.55 * wave; b.rightLeg.rx += 0.55 * wave;
    b.head.rx = 0;
  },
};

/** Skeletons without a bow stretch both arms out when they hunt. */
const skeleton: PoseOf = (r, clip) => {
  const b = bodyOf(r), base = upright()(r, clip), mushrooms = r.joint('mushrooms');
  return (v) => {
    base(v);
    mushrooms.visible = !v.sheared;
    // 1.8.9's hold their arms out like zombies, but the wither's
    if (v.era < 9) { if (v.right !== 'bow') { deadArms(b, v, true); swayBoth(b, v); } return; }
    if (!v.aggressive || v.archer) return;
    const a = sin(v.swing * PI), down = sin((1 - (1 - v.swing) ** 2) * PI), y = 0.1 - a * 0.6;
    b.rightArm.rz = b.leftArm.rz = 0;
    b.rightArm.ry = -y; b.leftArm.ry = y;
    b.rightArm.rx = b.leftArm.rx = -PI / 2 - (a * 1.2 - down * 0.4);
    swayBoth(b, v);
  };
};
const swayBoth = (b: Pick<Body, 'rightArm' | 'leftArm'>, v: View): void => { sway(b.rightArm, v.age, 1); sway(b.leftArm, v.age, -1); };

/** An axe or a sword raised and brought down with both arms moving. */
function hew(b: Pick<Body, 'rightArm' | 'leftArm'>, v: View): void {
  const a = sin(v.swing * PI), down = sin((1 - (1 - v.swing) ** 2) * PI);
  b.rightArm.rz = b.leftArm.rz = 0;
  b.rightArm.ry = PI / 20; b.leftArm.ry = -PI / 20;
  const hit = v.leftHanded ? b.leftArm : b.rightArm, other = v.leftHanded ? b.rightArm : b.leftArm;
  hit.rx = -1.8849558 + cos(v.age * 0.09) * 0.15 + a * 2.2 - down * 0.4;
  other.rx = cos(v.age * 0.19) * 0.5 + a * 1.2 - down * 0.4;
  swayBoth(b, v);
}

const piglin = (ears: number, dead: boolean): PoseOf => (r) => {
  const b = bodyOf(r), rightEar = r.joint('right_ear'), leftEar = r.joint('left_ear'), cover = covers(r, COVERS);
  const { head, body, rightArm, leftArm } = b, both = dead;
  const alive: Ways = { blow: (_, v) => { if (v.swing > 0 && v.body === 'attacking') hew(b, v); else strike(b, v); } };
  return (v) => {
    // before 26.x living and dead ones have one class
    const dead = both || v.undead, ways = dead ? undead : alive;
    stand(b, v, ways);
    const beat = v.age * 0.1 + v.pos * 0.5, wide = 0.08 + v.speed * 0.4;
    leftEar.rz = -ears * DEG - cos(beat * 1.2) * wide;
    rightEar.rz = ears * DEG + cos(beat) * wide;
    if (!dead) {
      const main = v.leftHanded ? leftArm : rightArm;
      if (v.body === 'dancing') {
        const t = v.age / 60;
        rightEar.rz = PI / 6 + DEG * sin(t * 30) * 10;
        leftEar.rz = -PI / 6 - DEG * cos(t * 30) * 10;
        head.x += sin(t * 10); head.y += sin(t * 40) + 0.4;
        rightArm.rz = DEG * (70 + cos(t * 40) * 10); leftArm.rz = -rightArm.rz;
        rightArm.y += sin(t * 40) * 0.5 - 0.5; leftArm.y += sin(t * 40) * 0.5 + 0.5;
        body.y += sin(t * 40) * 0.35;
      } else if (v.body === 'attacking' && v.swing === 0) main.rx = -1.8;
      else if (v.body === 'crossbow_hold') crossbowHold(b, !v.leftHanded);
      else if (v.body === 'crossbow_charge') crossbowCharge(b, v, !v.leftHanded);
      else if (v.body === 'admiring') {
        head.rx = 0.5; head.ry = 0;
        const other = v.leftHanded ? rightArm : leftArm;
        other.ry = v.leftHanded ? -0.5 : 0.5; other.rx = -0.9;
      }
    }
    cover();
  };
};

const illager: PoseOf = (r) => {
  const b = bodyOf(r), folded = r.joint('arms'), hat = r.joint('hat'), { head, rightArm, leftArm, rightLeg, leftLeg } = b;
  return (v) => {
    look(head, v);
    hat.visible = v.hat;
    const step = cos(v.pos * STEP) * v.speed;
    for (const arm of [rightArm, leftArm]) arm.ry = arm.rz = 0;
    if (v.riding) {
      rightArm.rx = leftArm.rx = -PI / 5;
      rightLeg.rx = leftLeg.rx = -1.4137167;
      rightLeg.ry = PI / 10; leftLeg.ry = -PI / 10; rightLeg.rz = 0.07853982; leftLeg.rz = -0.07853982;
    } else {
      rightArm.rx = -step; leftArm.rx = step;
      rightLeg.rx = step * 0.7; leftLeg.rx = -step * 0.7;
      rightLeg.ry = rightLeg.rz = leftLeg.ry = leftLeg.rz = 0;
    }
    const wave = cos(v.age * STEP);
    switch (v.body) {
      case 'attacking': if (v.rightItem || v.leftItem) hew(b, v); else { deadArms(b, v, true); swayBoth(b, v); } break;
      case 'spell':
        rightArm.z = leftArm.z = 0; rightArm.x = -5; leftArm.x = 5;
        rightArm.rx = leftArm.rx = wave * 0.25;
        rightArm.rz = PI * 3 / 4; leftArm.rz = -PI * 3 / 4;
        break;
      case 'bow':
        rightArm.ry = -0.1 + head.ry; rightArm.rx = -PI / 2 + head.rx;
        leftArm.rx = -0.9424779 + head.rx; leftArm.ry = head.ry - 0.4; leftArm.rz = PI / 2;
        break;
      case 'crossbow_hold': crossbowHold(b, true); break;
      case 'crossbow_charge': crossbowCharge(b, v, true); break;
      case 'celebrating':
        rightArm.z = leftArm.z = 0; rightArm.x = -5; leftArm.x = 5;
        rightArm.rx = leftArm.rx = wave * 0.05;
        rightArm.rz = 2.670354; leftArm.rz = -PI * 3 / 4;
        break;
    }
    folded.visible = v.body === 'crossed';
    rightArm.visible = leftArm.visible = !folded.visible;
  };
};

const enderman: PoseOf = (r) => {
  const b = bodyOf(r), hat = r.joint('hat'), hung = hat.parent === b.head.index;
  return (v) => {
    stand(b, v);
    for (const j of [b.rightArm, b.leftArm, b.rightLeg, b.leftLeg]) j.rx = clamp(j.rx * 0.5, -0.4, 0.4);
    if (v.carrying) { b.rightArm.rx = b.leftArm.rx = -0.5; b.rightArm.rz = 0.05; b.leftArm.rz = -0.05; }
    if (!hung) hat.copy(b.head);
    // the jaw (its head's second skin) stays where it was
    if (v.screaming) { b.head.y -= 5; if (hung) hat.y += 5; }
  };
};

const STAND_ORDER = ['head', 'body', 'leftArm', 'rightArm', 'leftLeg', 'rightLeg'] as const;
const armorStand: PoseOf = (r) => {
  const b = bodyOf(r), plate = r.joint('base_plate'), hat = r.joint('hat'), sticks = ['right_body_stick', 'left_body_stick', 'shoulder_stick'].map((n) => r.joint(n));
  const bare = r.has('base_plate'), cover = covers(r, COVERS);
  return (v) => {
    const s = v.stand;
    stand(b, v);
    if (s) STAND_ORDER.forEach((n, i) => { const j = b[n]; j.rx = s[i * 3] * DEG; j.ry = s[i * 3 + 1] * DEG; j.rz = s[i * 3 + 2] * DEG; });
    if (bare) {
      hat.visible = false;
      b.rightArm.visible = b.leftArm.visible = v.standArms;
      plate.visible = v.standPlate;
      // the plate does not turn with the stand
      plate.ry = -v.bodyYaw;
      for (const j of sticks) { j.rx = b.body.rx; j.ry = b.body.ry; j.rz = b.body.rz; }
    } else cover();
  };
};

const player: PoseOf = (r, clip) => {
  const base = upright()(r, clip), { body, rightArm, leftArm, rightLeg, leftLeg } = bodyOf(r);
  const skins = ['hat', 'jacket', 'left_sleeve', 'right_sleeve', 'left_pants', 'right_pants'].map((n) => r.joint(n));
  return (v) => {
    base(v);
    skins.forEach((j, i) => { j.visible = !(v.hiddenParts >> i & 1); });
    // of a spectator only the head is there
    if (v.spectator) for (const j of [body, rightArm, leftArm, rightLeg, leftLeg]) j.visible = false;
  };
};

/** The cape hangs on the body, turned round, and swings with the way. */
const cape: PoseOf = (r, clip) => {
  const base = player(r, clip), cape = r.joint('cape');
  return (v) => {
    base(v);
    cape.turn('yxzy', -PI, (6 + v.capeLean / 2 + v.capeFlap) * DEG, v.capeSide / 2 * DEG, (180 - v.capeSide / 2) * DEG);
  };
};

const elytra: PoseOf = (r) => {
  const left = r.joint('left_wing'), right = r.joint('right_wing');
  return (v) => {
    left.y = right.y = v.crouching ? 3 : 0;
    left.rx = right.rx = v.wingX;
    left.ry = v.wingY; right.ry = -v.wingY;
    left.rz = v.wingZ; right.rz = -v.wingZ;
  };
};

const spinAttack: PoseOf = (r) => {
  const boxes = r.row('box');
  return (v) => { boxes.forEach((j, i) => { j.ry = v.age * -(45 + (i + 1) * 5) * DEG; }); };
};

const vex: PoseOf = (r) => {
  const b = bodyOf(r), rightWing = r.joint('right_wing'), leftWing = r.joint('left_wing');
  return (v) => {
    look(b.head, v);
    const bob = cos(v.age * 5.5 * DEG) * 0.1;
    b.rightArm.rz = PI / 5 + bob; b.leftArm.rz = -(PI / 5 + bob);
    b.body.rx = v.charging ? 0 : PI / 20;
    if (v.charging) {
      const empty = !v.rightItem && !v.leftItem, x = empty ? -1.2217305 : PI * 7 / 6;
      if (empty || v.rightItem) { b.rightArm.rx = x; b.rightArm.ry = PI / 12; b.rightArm.rz = -0.47123888 - bob; }
      if (empty || v.leftItem) { b.leftArm.rx = x; b.leftArm.ry = -PI / 12; b.leftArm.rz = 0.47123888 + bob; }
    }
    leftWing.ry = 1.0995574 + cos(v.age * 45.836624 * DEG) * DEG * 16.2; rightWing.ry = -leftWing.ry;
    leftWing.rx = rightWing.rx = 0.47123888;
    leftWing.rz = -0.47123888; rightWing.rz = 0.47123888;
  };
};

/** Before 1.19.3 a vex is a human with one leg and wings. */
const oldVex: PoseOf = (r, clip) => {
  if (r.has('root')) return vex(r, clip);
  const b = bodyOf(r), rightWing = r.joint('right_wing'), leftWing = r.joint('left_wing'), hat = r.joint('hat');
  return (v) => {
    stand(b, v);
    b.leftLeg.visible = false; hat.visible = false;
    if (v.charging) {
      if (!v.rightItem && !v.leftItem) { b.rightArm.rx = -PI / 2; b.leftArm.rx = -PI / 2; }
      if (v.rightItem) b.rightArm.rx = 3.7699115;
      if (v.leftItem) b.leftArm.rx = 3.7699115;
    }
    b.rightLeg.rx += PI / 5;
    rightWing.z = leftWing.z = 2; rightWing.y = leftWing.y = 1;
    rightWing.ry = 0.47123894 + cos(v.age * 0.8) * PI * 0.05; leftWing.ry = -rightWing.ry;
    leftWing.rz = -0.47123894; leftWing.rx = 0.47123894; rightWing.rx = 0.47123894; rightWing.rz = 0.47123894;
  };
};

export const HUMANOIDS: Record<string, PoseOf> = {
  humanoid: upright(), player, player_ears: player, player_cape: cape, elytra, spin_attack_effect: spinAttack,
  zombie: upright(undead), zombie_villager: upright(undead), giant_zombie: upright(undead), giant: upright(undead), drowned: upright(drowned),
  skeleton, enderman, illager,
  piglin: piglin(30, false), baby_piglin: piglin(5, false), zombified_piglin: piglin(30, true), baby_zombified_piglin: piglin(5, true),
  armor_stand: armorStand, armor_stand_armor: armorStand, vex: oldVex,
};
