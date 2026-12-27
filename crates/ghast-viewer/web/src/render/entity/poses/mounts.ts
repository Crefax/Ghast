/** What is ridden: horses and their kin, llamas, camels, striders, happy ghasts. */
import type { Joint } from '../rig.js';
import type { View } from '../view.js';
import { DEG, PI, STEP, clamp, cos, legsOf, look, max, min, mix, sin, type PoseOf } from './kit.js';
import { quadruped } from './beasts.js';

/** What foals and donkeys do otherwise than horses. */
interface Build {
  /** On the hind legs: how far these lean, how far the front ones rise and come forward, and their angle. */
  lean: number; rise: number; forth: number; front: number;
  tail: number;
  head(h: Joint, graze: number, rear: number): void;
}
const HORSE: Build = {
  lean: PI / 12, rise: 12, forth: 4, front: -PI / 3, tail: 0,
  head: (h, graze, rear) => { h.y += mix(graze, mix(rear, 0, -8), 7); h.z = mix(rear, h.z, -4); },
};
const FOAL: Build = {
  ...HORSE, rise: 4, forth: 0, tail: -PI / 2,
  head: (h, graze, rear) => { h.y += mix(graze, mix(rear, 0, -2), 2); h.z = mix(rear, h.z, -4); },
};
const YOUNG_DONKEY: Build = {
  lean: PI / 3, rise: 1, forth: 0.5, front: 0, tail: -PI / 4,
  head: (h, graze, rear) => { h.y = mix(graze, h.y, -1.2); h.z = mix(rear, h.z, -3.6); },
};

const equine = (build: Build, donkeyFoal = false): PoseOf => (r) => {
  const neck = r.joint('head_parts'), body = r.joint('body'), tail = r.joint('tail'), { rightHind, leftHind, rightFront, leftFront } = legsOf(r);
  const chests = [r.joint('left_chest'), r.joint('right_chest')], reins = [r.joint('left_saddle_line'), r.joint('right_saddle_line')];
  // 1.13 to 1.20 make the front legs and the head elsewhere and put them here; saddle and bridle are parts of the body
  const old = leftFront.y === 6, saddle = !old && r.has('left_saddle_line'), tack = old ? ['left_saddle_mouth', 'right_saddle_mouth', 'head_saddle', 'mouth_saddle_wrap', 'saddle'].map((n) => r.joint(n)) : [];
  return (v) => {
    if (old) { neck.y = 4; neck.z = -12; leftFront.y = 14; leftFront.z = -10; for (const j of tack) j.visible = v.saddled; }
    const { graze, rear, speed, pos, age } = v, down = 1 - rear, calm = 1 - max(rear, graze);
    const turn = clamp(v.headY, -20 * DEG, 20 * DEG);
    let nod = donkeyFoal ? -30 * DEG : v.headX;
    if (speed > 0.2 && !donkeyFoal) nod += cos(pos * 0.8) * 0.15 * speed;
    neck.rx = rear * (PI / 12 + nod) + graze * ((donkeyFoal ? PI / 2 : 2.1816616) + sin(age) * 0.05) + calm * (PI / 6 + nod + v.chew * sin(age) * 0.05);
    neck.ry = (rear + calm) * turn;
    build.head(neck, graze, rear);
    body.rx = rear * -PI / 4 + down * body.rx;
    leftFront.y -= build.rise * rear; leftFront.z += build.forth * rear;
    rightFront.y = leftFront.y; rightFront.z = leftFront.z;
    const lean = build.lean * rear, step = cos((v.inWater ? 0.2 : 1) * pos * STEP + PI), paw = cos(age * 0.6 + PI);
    leftHind.rx = lean - step * 0.5 * speed * down;
    rightHind.rx = lean + step * 0.5 * speed * down;
    leftFront.rx = (build.front + paw) * rear + step * 0.8 * speed * down;
    rightFront.rx = (build.front - paw) * rear - step * 0.8 * speed * down;
    // (the right one follows from where the left one is by then)
    if (donkeyFoal) { leftHind.y = mix(rear, leftHind.y, -0.3); rightHind.y = mix(rear, leftHind.y, -0.3); }
    tail.rx = build.tail + PI / 6 + speed * 0.75;
    tail.y += speed * v.ageScale; tail.z += speed * 2 * v.ageScale;
    tail.ry = v.tailFlick ? cos(age * 0.7) : 0;
    // (a saddle's model has the chests too, with nothing painted on them)
    for (const j of chests) j.visible = v.chest || saddle;
    for (const j of reins) j.visible = v.ridden && (!old || v.saddled);
  };
};

/** Horses before 1.13 have jointed legs, a neck and a jaw. */
const jointedHorse: PoseOf = (r) => {
  const j = (n: string): Joint => r.joint(n);
  const head = j('head'), upper = j('upper_mouth'), lower = j('lower_mouth'), neck = j('neck'), mane = j('mane'), body = j('body');
  const tails = [j('tail_base'), j('tail_middle'), j('tail_tip')], ears = [j('left_ear'), j('right_ear'), j('mule_left_ear'), j('mule_right_ear')];
  const leg = (n: string): [Joint, Joint, Joint] => [j(`${n}_leg`), j(`${n}_shin`), j(`${n}_hoof`)];
  const rightHind = leg('right_hind'), leftHind = leg('left_hind'), rightFront = leg('right_front'), leftFront = leg('left_front');
  const chests = [j('left_chest'), j('right_chest')];
  const saddle = ['saddle', 'saddle_front', 'saddle_back', 'left_strap', 'left_stirrup', 'right_strap', 'right_stirrup', 'bridle', 'left_bit', 'right_bit'].map(j);
  const straps = [j('left_strap'), j('left_stirrup'), j('right_strap'), j('right_stirrup')], bits = [j('bridle'), j('left_bit'), j('right_bit')];
  const reins = [j('left_rein'), j('right_rein')];
  /** Shin and hoof follow the leg's end. */
  const below = ([top, shin, hoof]: [Joint, Joint, Joint], bend: number): void => {
    shin.y = top.y + sin(PI / 2 + top.rx) * 7; shin.z = top.z + cos(-PI / 2 + top.rx) * 7;
    shin.rx = bend; hoof.y = shin.y; hoof.z = shin.z; hoof.rx = bend;
  };
  return (v) => {
    const { graze, rear, speed, pos, age } = v, down = 1 - rear, calm = 1 - max(rear, graze), turn = clamp(v.headY, -20 * DEG, 20 * DEG);
    const nod = v.headX + (speed > 0.2 ? cos(pos * 0.4) * 0.15 * speed : 0);
    head.y = 4; head.z = -10; tails[0].y = 3; body.rx = 0;
    head.rx = rear * (0.2617994 + nod) + graze * 2.18166 + calm * (0.5235988 + nod);
    head.ry = (rear + calm) * turn;
    head.y = rear * -6 + graze * 11 + calm * head.y; head.z = rear * -1 + graze * -10 + calm * head.z;
    tails[0].y = rear * 9 + down * tails[0].y; tails[1].z = rear * 18 + down * 14;
    body.rx = rear * -45 * DEG;
    for (const p of [neck, mane, upper, lower, ...ears]) { p.y = head.y; p.z = head.z; p.rx = head.rx; p.ry = head.ry; }
    upper.y = 0.02; upper.z = 0.02 - v.chew; lower.y = 0; lower.z = v.chew;
    upper.rx = -0.09424778 * v.chew; lower.rx = 0.15707964 * v.chew; upper.ry = lower.ry = 0;
    const step = cos(pos * STEP + PI) * speed, bob = cos(age * 0.6 + PI), lift = 60 * DEG;
    leftFront[0].y = -2 * rear + 9 * down; leftFront[0].z = -2 * rear - 8 * down;
    rightFront[0].y = leftFront[0].y; rightFront[0].z = leftFront[0].z;
    leftFront[0].rx = (-lift + bob) * rear + step * 0.8 * down; rightFront[0].rx = (-lift - bob) * rear - step * 0.8 * down;
    leftHind[0].rx = 15 * DEG * rear - step * 0.5 * down; rightHind[0].rx = 15 * DEG * rear + step * 0.5 * down;
    below(leftHind, -5 * DEG * rear + (-step * 0.5 - max(0, step * 0.5)) * down);
    below(rightHind, -5 * DEG * rear + (step * 0.5 - max(0, -step * 0.5)) * down);
    below(leftFront, (leftFront[0].rx + PI * max(0, 0.2 + bob * 0.2)) * rear + (step * 0.8 + max(0, step * 0.5)) * down);
    below(rightFront, (rightFront[0].rx + PI * max(0, 0.2 - bob * 0.2)) * rear + (-step * 0.8 + max(0, -step * 0.5)) * down);
    const wag = v.tailFlick ? cos(age * 0.7) : 0, hang = min(0, -1.3089 + speed * 1.5);
    tails[1].y = tails[0].y; tails[2].y = tails[0].y;
    tails[1].z = tails[2].z = tails[0].z;
    tails[0].ry = tails[1].ry = tails[2].ry = wag;
    tails[0].rx = tails[1].rx = hang; tails[2].rx = -0.2618 + hang;
    for (const p of chests) p.visible = v.chest;
    ears.forEach((p, i) => { p.visible = v.longEars === (i > 1); });
    if (v.saddled) {
      // the saddle goes up with the back, the bridle with the head; without a rider the straps hang straight
      saddle[0].y = rear * 0.5 + down * 2; saddle[0].z = rear * 11 + down * 2; saddle[0].rx = body.rx;
      for (const p of [saddle[1], saddle[2]]) { p.y = saddle[0].y; p.z = saddle[0].z; p.rx = body.rx; }
      for (const p of straps) { p.y = saddle[0].y; p.z = saddle[0].z; p.rx = v.ridden ? -PI / 3 : step / 3; p.rz = 0; }
      for (const p of bits) { p.y = head.y; p.z = head.z; p.rx = head.rx; p.ry = head.ry; }
      for (const p of reins) { p.y = head.y; p.z = head.z; p.rx = nod; p.ry = head.ry; }
      if (!v.ridden) { straps[0].rz = straps[1].rz = step / 5; straps[2].rz = straps[3].rz = -step / 5; }
    }
    for (const p of saddle) p.visible = v.saddled;
    for (const p of reins) p.visible = v.saddled && v.ridden;
  };
};

const llama: PoseOf = (r, clip) => {
  const base = quadruped(r, clip), chests = [r.joint('left_chest'), r.joint('right_chest')];
  return (v) => { base(v); for (const j of chests) j.visible = v.chest; };
};

const camel: PoseOf = (r, clip) => {
  const head = r.joint('head'), reins = r.joint('reins'), walk = clip('walk_animation');
  const started = ['sit', 'sit_pose', 'standup', 'idle', 'dash'].map((n) => [n, clip(`${n}_animation`)] as const);
  return (v) => {
    let down = clamp(v.headX, -25 * DEG, 45 * DEG);
    if (v.dashCooldown > 0) down = clamp(down + 45 * DEG * v.dashCooldown / 55, -25 * DEG, 70 * DEG);
    head.ry = clamp(v.headY, -30 * DEG, 30 * DEG); head.rx = down;
    walk.walk(v.pos, v.speed, 2, 2.5);
    for (const [name, c] of started) c.since(v.began(name), v.age);
    reins.visible = v.ridden;
  };
};

const strider = (small: boolean): PoseOf => (r) => {
  const body = r.joint('body'), rightLeg = r.joint('right_leg'), leftLeg = r.joint('left_leg');
  const rows = small ? [['bristle2', 'bristle1', 'bristle0'].map((n) => r.joint(n))]
    : ['right', 'left'].map((s) => ['top', 'middle', 'bottom'].map((n) => r.joint(`${s}_${n}_bristle`)));
  // how far the body and the legs stand above the ground's level
  const rest = small ? 17.25 : 2, foot = small ? 20 : 8, bounce = small ? 1 : 2;
  return (v) => {
    const speed = min(v.speed, 0.25), t = v.pos * 1.5, half = t / 2;
    if (v.ridden) body.rx = body.ry = 0; else look(body, v);
    body.rz = 0.1 * sin(t) * 4 * speed;
    body.y = rest - bounce * cos(t) * 2 * speed;
    leftLeg.rx = sin(half) * 2 * speed; rightLeg.rx = -leftLeg.rx;
    leftLeg.rz = PI / 18 * cos(half) * speed; rightLeg.rz = -leftLeg.rz;
    leftLeg.y = foot - 2 * sin(half) * 2 * speed; rightLeg.y = foot + 2 * sin(half) * 2 * speed;
    const flow = cos(t + PI) * speed, { age } = v;
    const add = [flow * 0.6 + 0.1 * sin(age * 0.4), flow * 1.2 + 0.1 * sin(age * 0.2), flow * 1.3 - 0.05 * sin(age * 0.4)];
    if (small) rows[0].forEach((j, i) => { j.rx += add[i]; });
    else rows.forEach((row, side) => row.forEach((j, i) => { j.rz = (side ? 1 : -1) * [0.87266463, 1.134464, 1.2217305][i] + add[i]; }));  };
};

const tentacles = (row: Joint[], v: View): void => { row.forEach((j, i) => { j.rx = 0.2 * sin(v.age * 0.3 + i) + 0.4; }); };
export const ghast: PoseOf = (r) => { const row = r.row('tentacle'); return (v) => tentacles(row, v); };
const happyGhast: PoseOf = (r) => {
  const row = r.row('tentacle'), body = r.joint('body');
  // a harness fits closer than the skin
  return (v) => { if (v.harness) body.scale(0.9375); tentacles(row, v); };
};
const harness: PoseOf = (r) => {
  const goggles = r.joint('goggles');
  return (v) => { goggles.rx = v.ridden ? 0 : -0.7854; goggles.y = v.ridden ? 14 : 9; };
};

const horse = (build: Build, donkeyFoal = false): PoseOf => (r, clip) => (r.has('left_hind_shin') ? jointedHorse : equine(build, donkeyFoal))(r, clip);

export const MOUNTS: Record<string, PoseOf> = {
  abstract_equine: horse(HORSE), horse: horse(HORSE), donkey: horse(HORSE), equine_saddle: horse(HORSE), baby_horse: horse(FOAL), baby_donkey: horse(YOUNG_DONKEY, true),
  llama, camel, camel_saddle: camel, strider: strider(false), baby_strider: strider(true), ghast, happy_ghast: happyGhast, happy_ghast_harness: harness,
};
