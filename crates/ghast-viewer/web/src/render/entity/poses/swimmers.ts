/** Fish, squids, dolphins, turtles' neighbours: what lives in the water. */
import { DEG, PI, clamp, cos, legsOf, look, min, sin, sqrt, type PoseOf } from './kit.js';

/** A tail that beats, harder and (salmon) faster on land. */
const beat = (tail: string, wide: number, fast: number, land = 1.5, landFast = 1): PoseOf => (r) => {
  const j = r.joint(tail);
  return (v) => { j.ry = -(v.inWater ? 1 : land) * wide * sin((v.inWater ? 1 : landFast) * fast * v.age); };
};

/** Pufferfish wave their side fins. */
const paddle = (right: string, left: string): PoseOf => (r) => {
  const a = r.joint(right), b = r.joint(left);
  return (v) => { a.rz = -0.2 + 0.4 * sin(v.age * 0.2); b.rz = -a.rz; };
};

const squid: PoseOf = (r) => { const arms = r.row('tentacle'); return (v) => { for (const j of arms) j.rx = v.tentacles; }; };

const dolphin: PoseOf = (r) => {
  const body = r.joint('body'), tail = r.joint('tail'), fin = r.joint('tail_fin');
  return (v) => {
    look(body, v);
    if (!v.moving) return;
    const c = cos(v.age * 0.3);
    body.rx -= 0.05 + 0.05 * c; tail.rx = -0.1 * c; fin.rx = -0.2 * c;
  };
};

const axolotl: PoseOf = (r) => {
  const [body, head, tail, top, left, right] = ['body', 'head', 'tail', 'top_gills', 'left_gills', 'right_gills'].map((n) => r.joint(n));
  const { rightHind, leftHind, rightFront, leftFront } = legsOf(r);
  const gills = (up: number, out: number): void => { top.rx += up; left.ry += out; right.ry -= out; };
  return (v) => {
    const { age } = v, rest = 1 - v.stirring;
    body.ry += v.headY;
    let k = min(v.stirring, v.wet);
    if (k > 1e-5) { // swimming
      const t = age * 0.33, s = sin(t), c = cos(t), sway = 0.13 * s;
      body.rx += (v.headX + sway) * k; body.y -= 0.45 * c * k; head.rx -= sway * 1.8 * k;
      gills((-0.5 * s - 0.8) * k, (0.3 * s + 0.9) * k);
      tail.ry += 0.3 * cos(t * 0.9) * k;
      leftHind.rx += 1.8849558 * k; leftHind.ry -= 0.4 * s * k; leftHind.rz += PI / 2 * k;
      leftFront.rx += 1.8849558 * k; leftFront.ry += (-0.2 * c - 0.1) * k; leftFront.rz += PI / 2 * k;
    }
    k = min(rest, v.wet);
    if (k > 1e-5) { // hanging in the water
      const c = cos(age * 0.075), tilt = (-0.15 + 0.075 * c) * k;
      body.rx += tilt; body.y -= sin(age * 0.075) * 0.15 * k; head.rx -= tilt;
      gills(0.2 * c * k, (-0.3 * c - 0.19) * k);
      leftHind.rx += (PI * 3 / 4 - c * 0.11) * k; leftHind.ry += 0.47123894 * k; leftHind.rz += 1.7278761 * k;
      leftFront.rx += (PI / 4 - c * 0.2) * k; leftFront.ry += 2.042035 * k;
      tail.ry += 0.5 * c * k;
    }
    k = min(v.stirring, v.grounded);
    if (k > 1e-5) { // crawling
      const c = cos(age * 0.11), hind = (c * c - 2 * c) / 5, front = 0.7 * c, turn = 0.09 * c * k;
      head.ry += turn; tail.ry += turn;
      const g = (0.6 - 0.08 * (c * c + 2 * sin(age * 0.11))) * k;
      gills(g, -g);
      leftHind.rx += 0.9424779 * k; leftHind.ry += (1.5 - hind) * k; leftHind.rz -= 0.1 * k;
      leftFront.rx += 1.0995574 * k; leftFront.ry += (PI / 2 - front) * k;
      rightHind.rx += 0.9424779 * k; rightHind.ry += (-1 - hind) * k;
      rightFront.rx += 1.0995574 * k; rightFront.ry += (-PI / 2 - front) * k;
    }
    k = min(rest, v.grounded);
    if (k > 1e-5) { // lying still
      const s = sin(age * 0.09), c = cos(age * 0.09), a = s * s - 2 * s, g = (0.6 + 0.05 * (c * c - 3 * s)) * k;
      head.rx -= 0.09 * a * k; head.rz -= 0.2 * k; tail.ry += (-0.1 + 0.1 * a) * k;
      gills(g, -g);
      leftHind.rx += 1.1 * k; leftHind.ry += k;
      leftFront.rx += 0.8 * k; leftFront.ry += 2.3 * k; leftFront.rz -= 0.5 * k;
    }
    k = v.playDead;
    if (k > 1e-5) {
      leftHind.rx += 1.4137167 * k; leftHind.ry += 1.0995574 * k; leftHind.rz += PI / 4 * k;
      leftFront.rx += PI / 4 * k; leftFront.ry += 2.042035 * k;
      body.rx -= 0.15 * k; body.rz += 0.35 * k;
    }
    // the right side does as the left one, but while it crawls
    k = 1 - min(v.grounded, v.stirring);
    if (k > 1e-5) for (const [a, b] of [[rightHind, leftHind], [rightFront, leftFront]]) { a.rx += b.rx * k; a.ry -= b.ry * k; a.rz -= b.rz * k; }
  };
};

const youngAxolotl: PoseOf = (r, clip) => {
  const walk = clip('walk_animation');
  const started = ['swim', 'idle_on_ground', 'idle_under_water', 'idle_on_ground_under_water', 'play_dead'].map((n) => [n, clip(`${n}_animation`)] as const);
  // on land the walk under water goes on top of the walk, and never under water: a slip of the game's
  const under = clip('walk_underwater_animation');
  return (v) => {
    if (v.began('walk') >= 0) walk.walk(v.pos, v.speed, 15, 30);
    under.since(v.began('walk'), v.age);
    for (const [name, c] of started) c.since(v.began(name), v.age);
  };
};

const frog: PoseOf = (r, clip) => {
  const throat = r.joint('croaking_body'), swim = clip('swim_animation'), walk = clip('walk_animation');
  const started = ['jump', 'croak', 'tongue', 'idle_water'].map((n) => [n, clip(`${n}_animation`)] as const);
  return (v) => {
    for (const [name, c] of started) c.since(v.began(name), v.age);
    if (v.inWater) swim.walk(v.pos, v.speed, 1, 2.5); else walk.walk(v.pos, v.speed, 1.5, 2.5);
    throat.visible = v.began('croak') >= 0;
  };
};

const nautilus: PoseOf = (r, clip) => {
  const body = r.joint('body'), corals = r.joint('corals'), swim = clip('swim_animation');
  return (v) => {
    body.ry = clamp(v.headY, -10 * DEG, 10 * DEG); body.rx = clamp(v.headX, -10 * DEG, 10 * DEG);
    swim.walk(v.pos + v.age / 5, v.speed + 0.2, 2, 3);
    corals.visible = !v.harness;
  };
};

/** Where the twelve spikes of a guardian point (from the middle of its body, 8 pixels). */
const SPIKES = [
  [0, -1, 1], [0, -1, -1], [1, -1, 0], [-1, -1, 0], [-1, 0, -1], [1, 0, -1], [1, 0, 1], [-1, 0, 1], [0, 1, 1], [0, 1, -1], [1, 1, 0], [-1, 1, 0],
] as const;
const guardian: PoseOf = (r) => {
  const head = r.joint('head'), eye = r.joint('eye'), spikes = r.row('spike'), tail = r.row('tail');
  return (v) => {
    look(head, v);
    const drawn = (1 - v.spikes) * 0.55;
    spikes.forEach((j, i) => {
      const out = 8 * (1 + cos(v.age * 1.5 + i) * 0.01 - drawn), [x, y, z] = SPIKES[i];
      j.x = x * out; j.y = 16 + y * out; j.z = z * out;
    });
    if (v.target) {
      const [x, y, z] = v.target, far = Math.hypot(x, z) || 1, yaw = v.bodyYaw + v.headY;
      eye.y = y > 0 ? 0 : 1;
      // how far to the side of where it faces the target is
      const side = (-sin(yaw) * -z + cos(yaw) * x) / far;
      eye.x = sqrt(Math.abs(side)) * 2 * Math.sign(side);
    }
    tail.forEach((j, i) => { j.ry = sin(v.swimTail) * PI * 0.05 * (i + 1); });
  };
};

export const SWIMMERS: Record<string, PoseOf> = {
  cod: beat('tail_fin', 0.45, 0.6), salmon: beat('body_back', 0.25, 0.6, 1.3, 1.7), tropical_fish_small: beat('tail', 0.45, 0.6), tropical_fish_large: beat('tail', 0.45, 0.6),
  tadpole: beat('tail', 0.25, 0.3), pufferfish_small: paddle('right_fin', 'left_fin'), pufferfish_mid: paddle('right_blue_fin', 'left_blue_fin'),
  pufferfish_big: paddle('right_blue_fin', 'left_blue_fin'), squid, dolphin, axolotl, adult_axolotl: axolotl, baby_axolotl: youngAxolotl, frog,
  nautilus, nautilus_armor: nautilus, nautilus_saddle: nautilus, zombie_nautilus_coral: nautilus, guardian,
};
