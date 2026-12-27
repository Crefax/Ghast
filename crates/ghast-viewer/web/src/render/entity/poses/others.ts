/** Villagers, golems, flying things, and the monsters that are like nothing else. */
import { DEG, PI, abs, clamp, cos, covers, look, max, min, mix, sin, stride, triangle, wrapPi, type PoseOf } from './kit.js';

const villager: PoseOf = (r) => {
  const head = r.joint('head'), nose = r.joint('nose'), loose = nose.parent !== head.index, rightLeg = r.joint('right_leg'), leftLeg = r.joint('left_leg');
  const cover = covers(r, [['hat', 'head'], ['jacket', 'body']]);
  return (v) => {
    look(head, v);
    if (v.unhappy) { head.rz = 0.3 * sin(0.45 * v.age); head.rx = 0.4; } else head.rz = 0;
    stride(rightLeg, leftLeg, v, 0.7);
    rightLeg.ry = leftLeg.ry = 0;
    if (loose) { nose.rx = head.rx; nose.ry = head.ry; }
    cover();
  };
};

const witch: PoseOf = (r, clip) => {
  const base = villager(r, clip), nose = r.joint('nose'), loose = nose.parent !== r.joint('head').index;
  return (v) => {
    base(v);
    if (loose) return;
    const t = v.age * 0.01 * (v.id % 10);
    nose.rx = sin(t) * 4.5 * DEG; nose.rz = cos(t) * 2.5 * DEG;
    if (v.rightItem || v.leftItem) { nose.x = 0; nose.y = 1; nose.z = -1.5; nose.rx = -0.9; }
  };
};

const ironGolem: PoseOf = (r) => {
  const [head, rightArm, leftArm, rightLeg, leftLeg] = ['head', 'right_arm', 'left_arm', 'right_leg', 'left_leg'].map((n) => r.joint(n));
  return (v) => {
    const t = triangle(v.pos, 13);
    if (v.attack > 0) rightArm.rx = leftArm.rx = -2 + 1.5 * triangle(v.attack, 10);
    else if (v.flower > 0) { rightArm.rx = -0.8 + 0.025 * triangle(v.flower, 70); leftArm.rx = 0; }
    else { rightArm.rx = (-0.2 + 1.5 * t) * v.speed; leftArm.rx = (-0.2 - 1.5 * t) * v.speed; }
    look(head, v);
    rightLeg.rx = -1.5 * t * v.speed; leftLeg.rx = -rightLeg.rx;
    rightLeg.ry = leftLeg.ry = 0;
  };
};

const snowGolem: PoseOf = (r) => {
  const head = r.joint('head'), chest = r.joint('upper_body'), rightArm = r.joint('right_arm'), leftArm = r.joint('left_arm');
  return (v) => {
    look(head, v);
    chest.ry = v.headY * 0.25;
    const s = sin(chest.ry) * 5, c = cos(chest.ry) * 5;
    leftArm.ry = chest.ry; rightArm.ry = chest.ry + PI;
    leftArm.x = c; leftArm.z = -s; rightArm.x = -c; rightArm.z = s;
  };
};

const copperGolem: PoseOf = (r, clip) => {
  const head = r.joint('head'), rightArm = r.joint('right_arm'), leftArm = r.joint('left_arm');
  const walk = clip('walk_animation'), carry = clip('walk_with_item_animation');
  const started = ['idle', 'interaction_get_item', 'interaction_get_no_item', 'interaction_drop_item', 'interaction_drop_no_item'].map((n) => [n, clip(`${n}_animation`), clip(n)] as const);
  return (v) => {
    look(head, v);
    if (!v.rightItem && !v.leftItem) walk.walk(v.pos, v.speed, 2, 2.5);
    else {
      carry.walk(v.pos, v.speed, 2, 2.5);
      rightArm.rx = min(rightArm.rx, -0.87266463); leftArm.rx = min(leftArm.rx, -0.87266463);
      rightArm.ry = min(rightArm.ry, -0.1134464); leftArm.ry = max(leftArm.ry, 0.1134464);
      rightArm.rz = min(rightArm.rz, -0.064577185); leftArm.rz = max(leftArm.rz, 0.064577185);
    }
    for (const [name, a, b] of started) { a.since(v.began(name), v.age); b.since(v.began(name), v.age); }
  };
};

// ---- flying

const bee: PoseOf = (r) => {
  const [bone, sting, front, middle, back, rightWing, leftWing, rightFeeler, leftFeeler] =
    ['bone', 'stinger', 'front_legs', 'middle_legs', 'back_legs', 'right_wing', 'left_wing', 'right_antenna', 'left_antenna'].map((n) => r.joint(n));
  return (v) => {
    sting.visible = v.stinger;
    if (!v.onGround) {
      rightWing.ry = 0; rightWing.rz = cos(v.age * 120.32113 * DEG) * PI * 0.15;
      leftWing.rx = rightWing.rx; leftWing.ry = 0; leftWing.rz = -rightWing.rz;
      front.rx = middle.rx = back.rx = PI / 4;
      if (!v.angry) {
        const s = cos(v.age * 0.18);
        bone.rx = 0.1 + s * PI * 0.025; bone.y -= s * 0.9;
        front.rx = -s * PI * 0.1 + PI / 8; back.rx = -s * PI * 0.05 + PI / 4;
        rightFeeler.rx = leftFeeler.rx = s * PI * 0.03;
      }
    }
    if (v.roll > 0) bone.rx += wrapPi(3.0915928 - bone.rx) * v.roll;
  };
};

const allay: PoseOf = (r) => {
  // the model has a part named root below its root
  const root = r.joints.find((j) => j.name === 'root') ?? r.root;
  const [head, body, rightArm, leftArm, rightWing, leftWing] = ['head', 'body', 'right_arm', 'left_arm', 'right_wing', 'left_wing'].map((n) => r.joint(n));
  return (v) => {
    const flap = cos(v.age * 20 * DEG + v.pos) * PI * 0.15 + v.speed, bob = v.age * 9 * DEG, fly = min(v.speed / 0.3, 1), hover = 1 - fly;
    if (v.dancing) {
      const s = cos(v.age * 8 * DEG + v.speed), still = 1 - v.spin;
      if (v.spinning) root.ry = PI * 4 * v.spin;
      root.rz = s * 16 * DEG * still; head.ry = s * 30 * DEG * still; head.rz = s * 14 * DEG * still;
    } else look(head, v);
    rightWing.rx = leftWing.rx = 0.43633232 * hover;
    rightWing.ry = -PI / 4 + flap; leftWing.ry = PI / 4 - flap;
    body.rx = fly * PI / 4;
    root.y += cos(bob) * 0.25 * hover;
    rightArm.rx = leftArm.rx = v.holding * mix(fly, -PI / 3, -1.134464);
    const sway = 0.43633232 - cos(bob + PI * 3 / 2) * PI * 0.075 * hover * (1 - v.holding);
    leftArm.rz = -sway; rightArm.rz = sway;
    rightArm.ry = 0.27925268 * v.holding; leftArm.ry = -rightArm.ry;
  };
};

/** Bats: keyframes from 1.20.3 on, before that the wings are worked out. */
const bat: PoseOf = (r, clip) => {
  const head = r.joint('head'), fly = clip('flying_animation'), rest = clip('resting_animation');
  if (r.has('feet')) return (v) => { if (v.sitting) head.ry = v.headY; fly.since(v.began('flying'), v.age); rest.since(v.began('resting'), v.age); };
  const [body, rightWing, leftWing, rightTip, leftTip] = ['body', 'right_wing', 'left_wing', 'right_wing_tip', 'left_wing_tip'].map((n) => r.joint(n));
  return (v) => {
    look(head, v);
    if (v.sitting) {
      // it hangs head down
      head.ry = PI - v.headY; head.rz = PI; head.y = -2; body.rx = PI;
      rightWing.x = -3; rightWing.y = 0; rightWing.z = 3; leftWing.x = 3; leftWing.y = 0; leftWing.z = 3;
      rightWing.rx = leftWing.rx = -0.15707964; rightWing.ry = -PI * 2 / 5; leftWing.ry = -rightWing.ry; rightTip.ry = -1.7278761; leftTip.ry = -rightTip.ry;
      return;
    }
    head.rz = 0; head.y = 0;
    body.rx = PI / 4 + cos(v.age * 0.1) * 0.15; body.ry = 0;
    rightWing.x = rightWing.y = rightWing.z = leftWing.x = leftWing.y = leftWing.z = 0;
    rightWing.ry = cos(v.age * 1.3) * PI * 0.25; leftWing.ry = -rightWing.ry;
    rightTip.ry = rightWing.ry * 0.5; leftTip.ry = -rightTip.ry;
  };
};

const phantom: PoseOf = (r) => {
  const [rightBase, rightTip, leftBase, leftTip, tail, tip] = ['right_wing_base', 'right_wing_tip', 'left_wing_base', 'left_wing_tip', 'tail_base', 'tail_tip'].map((n) => r.joint(n));
  return (v) => {
    const t = v.wings * 7.448451 * DEG;
    leftBase.rz = leftTip.rz = cos(t) * 16 * DEG; rightBase.rz = rightTip.rz = -leftBase.rz;
    tail.rx = tip.rx = -(5 + cos(t * 2) * 5) * DEG;
  };
};

const blaze: PoseOf = (r) => {
  const head = r.joint('head'), rods = r.row('part');
  return (v) => {
    const { age } = v;
    rods.forEach((j, i) => {
      const ring = i >> 2, k = (i & 3) * PI / 2;
      const a = [age * PI * -0.1, PI / 4 + age * PI * 0.03, 0.47123894 + age * PI * -0.05][ring] + k, far = [9, 7, 5][ring];
      j.x = cos(a) * far; j.z = sin(a) * far;
      j.y = ring < 2 ? (ring ? 2 : -2) + cos((i * 2 + age) * 0.25) : 11 + cos((i * 1.5 + age) * 0.5);
    });
    look(head, v);
  };
};

/** A model whose moves are all keyframes that start and stop. */
const played = (looks: boolean, ...names: string[]): PoseOf => (r, clip) => {
  const head = r.joint('head'), started = names.map((n) => [n, clip(`${n}_animation`)] as const);
  return (v) => { if (looks) look(head, v); for (const [name, c] of started) c.since(v.began(name), v.age); };
};

const creaking: PoseOf = (r, clip) => {
  const head = r.joint('head'), walk = clip('walk_animation'), rest = played(false, 'attack', 'invulnerable', 'death')(r, clip);
  return (v) => { look(head, v); if (!v.frozenInPlace) walk.walk(v.pos, v.speed, 1, 1); rest(v); };
};

const sniffer: PoseOf = (r, clip) => {
  const head = r.joint('head'), walk = clip('walk_animation'), search = clip('sniff_search_animation');
  const rest = played(false, 'dig', 'long_sniff', 'stand_up', 'happy', 'sniff_sniff')(r, clip), small = clip('baby_transform');
  return (v) => { look(head, v); (v.searching ? search : walk).walk(v.pos, v.speed, 9, 100); rest(v); if (v.baby) small.at(0); };
};

const armadillo: PoseOf = (r, clip) => {
  const [head, body, ball, tail, rightHind, leftHind] = ['head', 'body', 'cube', 'tail', 'right_hind_leg', 'left_hind_leg'].map((n) => r.joint(n));
  const walk = clip('walk_animation'), rest = played(false, 'roll_out', 'roll_up', 'peek')(r, clip);
  return (v) => {
    ball.visible = v.shell;
    rightHind.visible = leftHind.visible = tail.visible = !v.shell;
    // the ball hangs on the body, which is not drawn itself then
    body.bare = v.shell;
    if (!v.shell) { head.rx = clamp(v.headX, -22.5 * DEG, 25 * DEG); head.ry = clamp(v.headY, -32.5 * DEG, 32.5 * DEG); walk.walk(v.pos, v.speed, 16.5, 2.5); }
    rest(v);
  };
};

const warden: PoseOf = (r, clip) => {
  const [head, body, rightArm, leftArm, rightLeg, leftLeg, rightTendril, leftTendril] =
    ['head', 'body', 'right_arm', 'left_arm', 'right_leg', 'left_leg', 'right_tendril', 'left_tendril'].map((n) => r.joint(n));
  const rest = played(false, 'attack', 'sonic_boom', 'digging', 'emerge', 'roar', 'sniff')(r, clip);
  return (v) => {
    look(head, v);
    const k = min(0.5, 3 * v.speed), low = min(0.35, k), t = v.pos * 0.8662, c = cos(t), s = sin(t), w = v.age * 0.1;
    head.rz += 0.3 * s * k + 0.06 * cos(w); head.rx += 1.2 * cos(t + PI / 2) * low + 0.06 * sin(w);
    body.rz = 0.1 * s * k + 0.025 * sin(w); body.rx = c * low + 0.025 * cos(w);
    leftLeg.rx = c * k; rightLeg.rx = -c * k;
    leftArm.rx = -0.8 * c * k; rightArm.rx = -0.8 * s * k;
    for (const j of [leftArm, rightArm]) { j.ry = j.rz = 0; j.y = -13; j.z = 1; }
    leftArm.x = 13; rightArm.x = -13;
    leftTendril.rx = v.tendrils * cos(v.age * 2.25) * PI * 0.1; rightTendril.rx = -leftTendril.rx;
    rest(v);
  };
};

const wither: PoseOf = (r) => {
  const [center, right, left, ribs, tail] = ['center_head', 'right_head', 'left_head', 'ribcage', 'tail'].map((n) => r.joint(n));
  return (v) => {
    const [rx, ry, lx, ly] = v.sideHeads, c = cos(v.age * 0.1);
    right.rx = rx; right.ry = ry; left.rx = lx; left.ry = ly;
    ribs.rx = (0.065 + 0.05 * c) * PI;
    tail.x = -2; tail.y = 6.9 + cos(ribs.rx) * 10; tail.z = -0.5 + sin(ribs.rx) * 10; tail.rx = (0.265 + 0.1 * c) * PI;
    look(center, v);
  };
};

/** The dragon: neck and tail lie along the way it flew, five and twelve joints of ten pixels. */
const dragon: PoseOf = (r) => {
  const neck = r.row('neck'), tail = r.row('tail');
  const [head, jaw, body, rightWing, rightTip, leftWing, leftTip] = ['head', 'jaw', 'body', 'right_wing', 'right_wing_tip', 'left_wing', 'left_wing_tip'].map((n) => r.joint(n));
  const limbs = ['left', 'right'].map((s) => ['front_leg', 'front_leg_tip', 'front_foot', 'hind_leg', 'hind_leg_tip', 'hind_foot'].map((n) => r.joint(`${s}_${n}`)));
  const far = (a: number, b: number): number => wrapPi(a - b);
  return (v) => {
    const t = v.wings * PI * 2, trail = v.trail ?? (() => [0, 0] as const);
    jaw.rx = (sin(t) + 1) * 0.2;
    let bounce = sin(t - 1) + 1;
    bounce = (bounce * bounce + bounce * 2) * 0.05;
    r.root.y = (bounce - 2) * 16; r.root.z = -48; r.root.rx = bounce * 2 * DEG;
    const start = trail(6), bank = far(trail(5)[1], trail(10)[1]), way = trail(5)[1] + bank / 2;
    let { x, y, z } = neck[0];
    neck.forEach((j, i) => {
      const [height, yaw] = trail(5 - i);
      j.ry = far(yaw, start[1]) * 1.5;
      j.rx = cos(i * 0.45 + t) * 0.15 + (v.sitting ? i : height - start[0]) * DEG * 7.5;
      j.rz = -far(yaw, way) * 1.5;
      j.x = x; j.y = y; j.z = z;
      x -= sin(j.ry) * cos(j.rx) * 10; y += sin(j.rx) * 10; z -= cos(j.ry) * cos(j.rx) * 10;
    });
    const now = trail(0);
    head.x = x; head.y = y; head.z = z;
    head.ry = far(now[1], start[1]); head.rx = v.sitting ? 45 * DEG : 0; head.rz = -far(now[1], way);
    body.rz = -bank * 1.5;
    leftWing.rx = 0.125 - cos(t) * 0.2; leftWing.ry = -0.25; leftWing.rz = -(sin(t) + 0.125) * 0.8;
    leftTip.rz = (sin(t + 2) + 0.5) * 0.75;
    rightWing.rx = leftWing.rx; rightWing.ry = -leftWing.ry; rightWing.rz = -leftWing.rz; rightTip.rz = -leftTip.rz;
    const b = bounce * 0.1;
    for (const [front, shin, foot, hind, hindShin, hindFoot] of limbs) {
      hind.rx = 1 + b; hindShin.rx = 0.5 + b; hindFoot.rx = 0.75 + b; front.rx = 1.3 + b; shin.rx = -0.5 - b; foot.rx = 0.75 + b;
    }
    const root = trail(11);
    let sag = 0;
    ({ x, y, z } = tail[0]);
    tail.forEach((j, i) => {
      const [height, yaw] = trail(12 + i);
      sag += sin(i * 0.45 + t) * 0.05;
      j.ry = far(yaw, root[1]) * 1.5 + PI; j.rx = sag + (height - root[0]) * DEG * 7.5; j.rz = far(yaw, way) * 1.5;
      j.x = x; j.y = y; j.z = z;
      y += sin(j.rx) * 10; z -= cos(j.ry) * cos(j.rx) * 10; x -= sin(j.ry) * cos(j.rx) * 10;
    });
  };
};

const shulker: PoseOf = (r) => {
  const lid = r.joint('lid'), head = r.joint('head');
  return (v) => {
    const a = (0.5 + v.peek) * PI, q = sin(a) - 1;
    lid.x = lid.z = 0; lid.y = 16 + sin(a) * 8 + (a > PI ? sin(v.age * 0.1) * 0.7 : 0);
    lid.ry = v.peek > 0.3 ? q ** 4 * PI * 0.125 : 0;
    // (before 26.x the head is a hidden part, drawn by itself)
    head.visible = true;
    head.rx = v.headX; head.ry = v.headY - PI;
  };
};

const magmaCube: PoseOf = (r) => { const slices = r.row('cube'); return (v) => { slices.forEach((j, i) => { j.y = (i - 4) * max(0, v.squish) * 1.7; }); }; };

/** Worms: every segment follows the one before. */
const worm = (turn: number, shift: number): PoseOf => (r) => {
  const parts = r.row('segment'), layers = r.row('layer');
  return (v) => {
    parts.forEach((j, i) => {
      const t = v.age * 0.9 + i * 0.15 * PI, k = abs(i - 2);
      j.ry = cos(t) * PI * turn * (1 + k); j.x = sin(t) * PI * shift * k;
    });
    layers.forEach((j, i) => { const p = parts[[2, 4, 1][i]]; j.ry = p.ry; if (i) j.x = p.x; });
  };
};

export const OTHERS: Record<string, PoseOf> = {
  villager, witch, iron_golem: ironGolem, snow_golem: snowGolem, copper_golem: copperGolem, bee, allay, bat, phantom, blaze,
  breeze: played(false, 'idle', 'shoot', 'slide', 'slide_back', 'inhale', 'jump'), creaking, sniffer, armadillo, warden, wither_boss: wither, wither,
  ender_dragon: dragon, dragon, shulker, magma_cube: magmaCube, silverfish: worm(0.05, 0.2), endermite: worm(0.01, 0.1),
};
