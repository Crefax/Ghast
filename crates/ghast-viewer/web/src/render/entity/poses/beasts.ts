/** Animals on four legs, birds, and monsters built like them. */
import type { Joint } from '../rig.js';
import type { View } from '../view.js';
import { DEG, PI, STEP, abs, cos, legsOf, look, mix, mixAngle, sin, triangle, trot, type PoseOf } from './kit.js';

export const quadruped: PoseOf = (r) => {
  const head = r.joint('head'), legs = legsOf(r);
  return (v) => { look(head, v); trot(legs, v); };
};

const sheep: PoseOf = (r, clip) => {
  const base = quadruped(r, clip), head = r.joint('head');
  return (v) => { base(v); head.y += v.eatDown * 9 * v.ageScale; head.rx = v.eatAngle; };
};

const goat = (small: boolean): PoseOf => (r, clip) => {
  const base = quadruped(r, clip), head = r.joint('head'), left = r.joint('left_horn'), right = r.joint('right_horn');
  return (v) => {
    base(v);
    left.visible = v.leftHorn; right.visible = v.rightHorn;
    if (v.ram) head.rx = v.ram; else if (small) head.rx = PI / 8;
  };
};

const polarBear: PoseOf = (r, clip) => {
  const base = quadruped(r, clip), head = r.joint('head'), body = r.joint('body'), { rightFront, leftFront } = legsOf(r);
  // before 26.x its trunk is made upright and laid down by the pose
  const upright = body.rx === 0;
  return (v) => {
    base(v);
    const up = v.standUp * v.standUp, k = v.ageScale, lying = upright && v.era < 26 ? PI / 2 : 0;
    body.rx += lying - up * PI * 0.35; body.y += up * k * 2;
    rightFront.y -= up * k * 20; rightFront.z += up * k * 4;
    leftFront.y = rightFront.y; leftFront.z = rightFront.z;
    rightFront.rx -= up * PI * 0.45; leftFront.rx -= up * PI * 0.45;
    head.y -= up * 24; head.z += up * 13; head.rx += up * PI * 0.15;
  };
};

const panda = (small: boolean): PoseOf => (r, clip) => {
  const base = quadruped(r, clip), head = r.joint('head'), body = r.joint('body'), legs = legsOf(r), { rightHind, leftHind, rightFront, leftFront } = legs;
  return (v) => {
    base(v);
    const { age } = v;
    head.rz = 0;
    if (v.unhappy) {
      head.ry = head.rz = 0.35 * sin(0.6 * age);
      rightFront.rx = -0.75 * sin(0.3 * age); leftFront.rx = -rightFront.rx;
    }
    if (v.sneeze >= 0) {
      if (v.sneeze < 15) head.rx = -PI / 4 * v.sneeze / 14;
      else if (v.sneeze < 20) head.rx = -PI / 4 + PI / 4 * Math.floor((v.sneeze - 15) / 5);
    }
    if (v.sit > 0) {
      body.rx = mixAngle(v.sit, body.rx, small ? PI / 18 : 1.7407963);
      if (small) {
        body.z = mix(v.sit, body.z, -1.5); head.z = mix(v.sit, head.z, -11.5); head.y = mix(v.sit, head.y, 17.5);
        rightFront.z = leftFront.z = mix(v.sit, rightFront.z, -5); rightHind.z = leftHind.z = mix(v.sit, rightHind.z, 3);
      } else head.rx = mixAngle(v.sit, head.rx, PI / 2);
      rightFront.rz = -0.27079642; leftFront.rz = 0.27079642; rightHind.rz = 0.5707964; leftHind.rz = -0.5707964;
      if (v.eating) { const chew = 0.2 * sin(age * 0.6); head.rx = PI / 2 + chew; rightFront.rx = leftFront.rx = -0.4 - chew; }
      if (v.scared) { head.rx = 2.1707964; rightFront.rx = leftFront.rx = -0.9; }
    }
    if (v.onBack > 0) {
      rightHind.rx = -0.6 * sin(age * 0.15); leftHind.rx = -rightHind.rx;
      rightFront.rx = 0.3 * sin(age * 0.25); leftFront.rx = -rightFront.rx;
      head.rx = mixAngle(v.onBack, head.rx, PI / 2);
    }
    if (v.roll > 0) {
      head.rx = mixAngle(v.roll, head.rx, 2.0561945);
      const kick = 0.5 * sin(age * 0.5);
      rightHind.rx = leftFront.rx = -kick; leftHind.rx = rightFront.rx = kick;
    }
  };
};

const turtle: PoseOf = (r, clip) => {
  const base = quadruped(r, clip), belly = r.joint('egg_belly'), grown = r.has('egg_belly'), { rightHind, leftHind, rightFront, leftFront } = legsOf(r);
  return (v) => {
    base(v);
    if (v.inWater || !v.onGround) {
      const a = cos(v.pos * STEP * 0.6) * 0.5 * v.speed;
      rightHind.rx = a; leftHind.rx = -a; rightFront.rz = -a; leftFront.rz = a;
    } else {
      const t = v.pos * 5, front = cos((v.laying ? 4 : 1) * t) * 8 * v.speed * (v.laying ? 2 : 1), hind = cos(t) * 3 * v.speed;
      rightFront.ry = -front; leftFront.ry = front;
      rightHind.ry = -hind; leftHind.ry = hind;
    }
    belly.visible = v.egg;
    if (v.egg && grown) r.root.y -= 1;
  };
};

/** Creepers and foxes put the left foot first: of theirs the names of the sides are swapped. */
const leftFirst = (l: ReturnType<typeof legsOf>): typeof l => ({ rightHind: l.leftHind, leftHind: l.rightHind, rightFront: l.leftFront, leftFront: l.rightFront });
const creeper: PoseOf = (r) => {
  const head = r.joint('head'), legs = legsOf(r), swapped = leftFirst(legs);
  return (v) => { look(head, v); trot(v.era < 26 ? legs : swapped, v); };
};

const spider: PoseOf = (r) => {
  const head = r.joint('head');
  const pairs = ['hind', 'middle_hind', 'middle_front', 'front'].map((n): [Joint, Joint] => [r.joint(`right_${n}_leg`), r.joint(`left_${n}_leg`)]);
  const phase = [0, PI, PI / 2, PI * 3 / 2];
  // before 26.x the legs are made straight and spread by the pose
  const spread = pairs[0][0].rz ? 0 : 1, out = [PI / 4, PI / 8, -PI / 8, -PI / 4], down = [PI / 4, 0.58119464, 0.58119464, PI / 4];
  return (v) => {
    look(head, v);
    const t = v.pos * STEP;
    pairs.forEach(([right, left], i) => {
      const swing = -cos(t * 2 + phase[i]) * 0.4 * v.speed + spread * out[i], lift = abs(sin(t + phase[i]) * 0.4) * v.speed - spread * down[i];
      right.ry += swing; left.ry -= swing;
      right.rz += lift; left.rz -= lift;
    });
  };
};

const hoglin = (small: boolean): PoseOf => (r) => {
  const head = r.joint('head'), rightEar = r.joint('right_ear'), leftEar = r.joint('left_ear'), { rightHind, leftHind, rightFront, leftFront } = legsOf(r);
  return (v) => {
    const flap = v.speed * sin(v.pos);
    rightEar.rz = -PI * 2 / 9 - flap; leftEar.rz = PI * 2 / 9 + flap;
    head.ry = v.headY;
    // the head is thrown up in the middle of the blow
    const toss = 1 - abs(10 - 2 * v.attack) / 10;
    head.rx = mix(toss, 0.87266463, -PI / 9);
    if (small) head.y += toss * 2.5;
    rightFront.rx = leftHind.rx = cos(v.pos) * 1.2 * v.speed;
    leftFront.rx = rightHind.rx = -rightFront.rx;
  };
};

const ravager: PoseOf = (r) => {
  const neck = r.joint('neck'), head = r.joint('head'), mouth = r.joint('mouth'), legs = legsOf(r);
  return (v) => {
    const { attack } = v;
    if (attack > 0) {
      const k = (1 + triangle(attack, 10)) * 0.5, out = k * k * k * 12;
      neck.z = -6.5 + out;
      neck.y = -7 - out * sin(neck.rx);
      mouth.rx = attack > 5 ? sin((attack - 4) / 4) * PI * 0.4 : PI / 20 * sin(PI * attack / 10);
    } else {
      neck.x = 0; neck.y = -7 + sin(neck.rx); neck.z = 5.5;
      const dazed = v.stunned > 0;
      neck.rx = dazed ? 0.21991149 : 0;
      mouth.rx = PI * (dazed ? 0.05 : 0.01);
      if (dazed) neck.x = sin(v.stunned / 4) * 3;
      else if (v.roar > 0) mouth.rx = PI / 2 * sin(v.roar * PI * 0.25);
    }
    look(head, v);
    trot(legs, v, 0.4);
  };
};

const chicken = (looks: boolean): PoseOf => (r) => {
  const head = r.joint('head'), beak = r.joint('beak'), chin = r.joint('red_thing'), hung = beak.parent === head.index;
  const rightLeg = r.joint('right_leg'), leftLeg = r.joint('left_leg'), rightWing = r.joint('right_wing'), leftWing = r.joint('left_wing');
  return (v) => {
    if (looks) { look(head, v); if (!hung) { beak.rx = chin.rx = head.rx; beak.ry = chin.ry = head.ry; } }
    const a = cos(v.pos * STEP) * 1.4 * v.speed;
    rightLeg.rx = a; leftLeg.rx = -a;
    rightWing.rz = (sin(v.flap) + 1) * v.flapSpeed; leftWing.rz = -rightWing.rz;
  };
};

const parrot: PoseOf = (r) => {
  const [head, body, tail, rightWing, leftWing, rightLeg, leftLeg] = ['head', 'body', 'tail', 'right_wing', 'left_wing', 'right_leg', 'left_leg'].map((n) => r.joint(n));
  const all = [head, body, tail, rightWing, leftWing];
  return (v) => {
    look(head, v);
    const wing = (sin(v.flap) + 1) * v.flapSpeed;
    if (v.dancing) {
      const x = cos(v.age), y = sin(v.age);
      leftLeg.rz = -PI / 9; rightLeg.rz = PI / 9;
      for (const j of all) { j.x += x; j.y += y; }
      head.rx = head.ry = 0; head.rz = sin(v.age) * 0.4;
      leftWing.rz = -0.0873 - wing; rightWing.rz = 0.0873 + wing;
      return;
    }
    if (v.sitting) {
      for (const j of [...all, leftLeg, rightLeg]) j.y += 1.9;
      tail.rx += PI / 6; leftWing.rz = -0.0873; rightWing.rz = 0.0873; leftLeg.rx += PI / 2; rightLeg.rx += PI / 2;
      return;
    }
    if (v.perched) { /* on a shoulder: it only sways */ } else if (v.onGround) { const a = cos(v.pos * STEP) * 1.4 * v.speed; leftLeg.rx += a; rightLeg.rx -= a; }
    else { leftLeg.rx += PI * 2 / 9; rightLeg.rx += PI * 2 / 9; }
    for (const j of [...all, leftLeg, rightLeg]) j.y += wing * 0.3;
    tail.rx += cos(v.pos * STEP) * 0.3 * v.speed;
    leftWing.rz = -0.0873 - wing; rightWing.rz = 0.0873 + wing;
  };
};

/** How far a part of a wolf is turned while it shakes the water off: the shaking runs from head to tail. */
function shaken(v: View, behind: number): number {
  const k = Math.max(0, Math.min(1, (v.shake + behind) / 1.8));
  return sin(k * PI) * sin(k * PI * 11) * 0.15 * PI;
}

const wolf = (small: boolean): PoseOf => (r) => {
  const head = r.joint('head'), crown = r.find('real_head') ?? head, body = r.joint('body'), mane = r.joint('upper_body'), tail = r.joint('tail'), tuft = r.find('real_tail') ?? tail;
  const legs = legsOf(r), { rightHind, leftHind, rightFront, leftFront } = legs;
  return (v) => {
    tail.ry = v.angry ? 0 : cos(v.pos * STEP) * 1.4 * v.speed;
    if (v.sitting) {
      const k = v.ageScale;
      body.y += 4 * k; body.z -= 2 * k; body.rx = small ? -PI / 4 : PI / 4;
      tail.y += 9 * k; tail.z -= 2 * k;
      for (const j of [rightHind, leftHind]) { j.y += 6.7 * k; j.z -= 5 * k; j.rx = PI * 3 / 2; }
      for (const j of [rightFront, leftFront]) { j.rx = 5.811947; j.y += k; }
      rightFront.x += 0.01 * k; leftFront.x -= 0.01 * k;
      mane.y += 2; mane.rx = PI * 2 / 5; mane.ry = 0;
    } else trot(legs, v);
    body.rz = shaken(v, -0.16);
    crown.rz = v.headRoll + shaken(v, 0);
    mane.rz = shaken(v, -0.08);
    tuft.rz = shaken(v, -0.2);
    look(head, v);
    tail.rx = v.tail;
  };
};

const feline = (small: boolean): PoseOf => (r) => {
  const head = r.joint('head'), body = r.joint('body'), tail = r.joint('tail1'), tip = r.joint('tail2'), { rightHind, leftHind, rightFront, leftFront } = legsOf(r);
  return (v) => {
    const k = v.ageScale, low = v.crouching, fast = v.sprinting, a = v.pos * STEP;
    if (low) { body.y += k; head.y += 2 * k; tail.y += k; tip.y -= 4 * k; tip.z += 2 * k; tail.rx = tip.rx = PI / 2; }
    else if (fast) { tip.y = tail.y; tip.z += 2 * k; tail.rx = tip.rx = PI / 2; }
    look(head, v);
    if (!v.sitting) {
      if (!small) body.rx = PI / 2;
      leftHind.rx = cos(a) * v.speed;
      rightHind.rx = cos(a + (fast ? 0.3 : PI)) * v.speed;
      leftFront.rx = cos(a + PI + (fast ? 0.3 : 0)) * v.speed;
      rightFront.rx = cos(a + (fast ? PI : 0)) * v.speed;
      tip.rx = 1.7278761 + (fast ? PI / 10 : low ? 0.47123894 : PI / 4) * cos(v.pos) * v.speed;
    } else if (small) {
      body.rx -= 0.43633232; body.y += 1.25; head.z += 0.75;
      tail.rx += 0.5454154; tail.y += 4; tail.z -= 0.9;
      leftHind.z -= 0.9; rightHind.z -= 0.9;
    } else {
      body.rx = PI / 4; body.y -= 4 * k; body.z += 5 * k;
      head.y -= 3.3 * k; head.z += k;
      tail.y += 8 * k; tail.z -= 2 * k; tip.y += 2 * k; tip.z -= 0.8 * k;
      tail.rx = 1.7278761; tip.rx = 2.670354;
      for (const j of [leftFront, rightFront]) { j.rx = -PI / 20; j.y += 2 * k; j.z -= 2 * k; }
      for (const j of [leftHind, rightHind]) { j.rx = -PI / 2; j.y += 3 * k; j.z -= 4 * k; }
    }
    const { lie } = v;
    if (lie > 0 && small) {
      body.x += 1;
      head.rx = mix(lie, head.rx, PI / 18); head.rz = mix(lie, head.rz, -PI * 5 / 12);
      head.x += 1.5; head.y += 0.75; head.z -= 0.5;
      rightFront.rx = -PI / 4; rightFront.x += 3.5; rightFront.y -= 0.5;
      leftFront.rx = -PI / 2; leftFront.x += 1.5; leftFront.y -= 1; leftFront.z -= 2;
      rightHind.rx = PI * 2 / 9; rightHind.ry = PI / 9; rightHind.rz = -PI / 9;
      rightHind.x += 2.5; rightHind.y -= 0.25; rightHind.z += 0.5;
      leftHind.x += 1.5; leftHind.z -= 1;
      tail.rx += mix(v.lieTail, tail.rx, -PI / 6); tail.ry += mix(v.lieTail, tail.ry, 0); tail.rz += mix(v.lieTail, tail.rz, -PI / 18);
      tail.x += 1; tail.y += 0.5; tail.z -= 0.25;
    } else if (lie > 0) {
      head.rz = mix(lie, head.rz, -1.2707963); head.ry = mix(lie, head.ry, 1.2707963);
      leftFront.rx = -1.2707963; rightFront.rx = -0.47079635; rightFront.rz = -0.2; rightFront.x += k;
      leftHind.rx = -0.4; rightHind.rx = 0.5; rightHind.rz = -0.5; rightHind.x += 0.8 * k; rightHind.y += 2 * k;
      tail.rx = mix(v.lieTail, tail.rx, 0.8); tip.rx = mix(v.lieTail, tip.rx, -0.4);
    }
    if (v.relax > 0) head.rx = mix(v.relax, head.rx, -0.58177644);
  };
};

const fox = (small: boolean): PoseOf => (r, clip) => {
  const head = r.joint('head'), body = r.joint('body'), tail = r.joint('tail'), legs = legsOf(r), { rightHind, leftHind, rightFront, leftFront } = legs;
  const four = [rightHind, leftHind, rightFront, leftFront], walk = clip('baby_walk_animation');
  return (v) => {
    const k = v.ageScale;
    head.rz = v.headRoll;
    for (const j of four) j.visible = !v.sleeping || v.crouching;
    if (small) walk.walk(v.pos, v.speed, 1, 2.5); else trot(legs, v);
    if (v.crouching) {
      body.rx += 0.10471976; head.y += v.crouch * k; body.y += v.crouch / (small ? 6 : 1);
      const wiggle = cos(v.age) * 0.05;
      body.ry = rightHind.rz = leftHind.rz = wiggle; rightFront.rz = leftFront.rz = wiggle / 2;
    } else if (v.sleeping) {
      body.rz = -PI / 2;
      if (small) {
        body.rx = -PI / 18; body.y += 1.5; body.z -= 1.5; body.x -= 1.5;
        tail.rx = -2.1816616; tail.x -= 0.7; tail.z += 0.6; tail.y += 0.9;
        head.x -= 2; head.y += 2.8; head.z -= 4;
      } else { body.y += 5; tail.rx = -PI * 5 / 6; head.x += 2; head.y += 2.99; }
    } else if (v.sitting) {
      rightFront.rx = leftFront.rx = -PI / 12;
      if (small) {
        body.rx = -0.959931; body.z -= 4.5 * k; body.y += 3 * k;
        tail.y -= 0.6; tail.z -= 2 * k; tail.rx = 0.95993114; head.y -= 0.75;
        rightFront.z -= 1.5; leftFront.z -= 1.5; rightFront.x += 0.01; leftFront.x -= 0.01;
        rightHind.z -= 3.75; leftHind.z -= 3.75; rightHind.x += 0.01; leftHind.x -= 0.01;
      } else {
        body.rx = PI / 6; body.y -= 7; body.z += 3;
        tail.rx = PI / 4; tail.z -= 1; head.y -= 6.5; head.z += 2.75;
        for (const j of [rightHind, leftHind]) { j.rx = -PI * 5 / 12; j.y += 4; j.z -= 0.25; }
      }
    }
    if (v.pouncing && !small) { body.y -= v.crouch / 2; head.y -= v.crouch / 2; }
    if (v.sleeping) { head.rx = 0; head.ry = -PI * 2 / 3; head.rz = cos(v.age * 0.027) / 22; }
    else if (!v.stuck && !v.crouching) look(head, v);
    if (v.stuck) {
      const a = cos(v.age * 0.67 * 0.4662) * 0.1;
      rightHind.rx = leftFront.rx = a; leftHind.rx = rightFront.rx = -a;
    }
  };
};

/** Rabbits: keyframes from 26.1 on, before that the hop is worked out. */
const rabbit: PoseOf = (r, clip) => {
  const head = r.joint('head'), hop = clip('hop_animation'), tilt = clip('idle_head_tilt_animation');
  if (r.has('frontlegs')) return (v) => {
    if (!(v.began('idle_head_tilt') >= 0)) look(head, v);
    hop.since(v.began('hop'), v.age);
    tilt.since(v.began('idle_head_tilt'), v.age);
  };
  const [nose, rightEar, leftEar, rightHaunch, leftHaunch, rightFoot, leftFoot, rightFront, leftFront] =
    ['nose', 'right_ear', 'left_ear', 'right_haunch', 'left_haunch', 'right_hind_foot', 'left_hind_foot', 'right_front_leg', 'left_front_leg'].map((n) => r.joint(n));
  return (v) => {
    for (const j of [head, nose, rightEar, leftEar]) j.rx = v.headX;
    head.ry = nose.ry = v.headY;
    rightEar.ry = nose.ry - 0.2617994; leftEar.ry = nose.ry + 0.2617994;
    const jump = sin(v.hop * PI);
    leftHaunch.rx = rightHaunch.rx = (jump * 50 - 21) * DEG;
    leftFoot.rx = rightFoot.rx = jump * 50 * DEG;
    leftFront.rx = rightFront.rx = (jump * -40 - 11) * DEG;
  };
};

export const BEASTS: Record<string, PoseOf> = {
  quadruped, cow: quadruped, pig: quadruped, sheep, sheep_fur: sheep, goat: goat(false), baby_goat: goat(true), polar_bear: polarBear,
  panda: panda(false), baby_panda: panda(true), turtle, creeper, spider, hoglin: hoglin(false), baby_hoglin: hoglin(true), ravager,
  chicken: chicken(true), baby_chicken: chicken(false), parrot, wolf: wolf(false), baby_wolf: wolf(true),
  feline: feline(false), adult_feline: feline(false), baby_feline: feline(true), cat: feline(false), fox: fox(false), baby_fox: fox(true), rabbit,
};
