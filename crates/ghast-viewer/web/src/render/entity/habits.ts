/**
 * What single kinds of entities do by themselves on the client, tick by tick: wings that flap while there is no ground,
 * tails that rise, a head that goes down to the grass, animations that start with a pose. Written from the names of
 * 26.x; `kinOf` leads the older names there.
 */
import type { Being } from './being.js';
import { Lag, wrap } from './lag.js';
import { plain } from './uses.js';
import { STOPPED, type View } from './view.js';

export interface Habit {
  tick?(): void;
  at?(v: View, pt: number): void;
  /** An entity event by the game's number. */
  event?(status: number): void;
  /** Its body always lies as the entity does. */
  turnsBody?: false;
}

const { PI, min, max, sin, cos, abs } = Math, DEG = PI / 180;

/** Names of the versions before 1.13 to those of 26.x. */
const KIN: Record<string, string> = {
  PigZombie: 'zombified_piglin', zombie_pigman: 'zombified_piglin', LavaSlime: 'magma_cube', EntityHorse: 'horse', MushroomCow: 'mooshroom', SnowMan: 'snow_golem', snowman: 'snow_golem',
  VillagerGolem: 'iron_golem', villager_golem: 'iron_golem', Ozelot: 'ocelot', CaveSpider: 'cave_spider', WitherBoss: 'wither', EnderDragon: 'ender_dragon', XPOrb: 'experience_orb', xp_orb: 'experience_orb',
  PrimedTnt: 'tnt', FallingSand: 'falling_block', ArmorStand: 'armor_stand', ItemFrame: 'item_frame', LeashKnot: 'leash_knot', EnderCrystal: 'end_crystal', ender_crystal: 'end_crystal',
  Fireball: 'fireball', SmallFireball: 'small_fireball', WitherSkull: 'wither_skull', ThrownEnderpearl: 'ender_pearl', EyeOfEnderSignal: 'eye_of_ender', eye_of_ender_signal: 'eye_of_ender',
  ThrownPotion: 'splash_potion', potion: 'splash_potion', ThrownExpBottle: 'experience_bottle', xp_bottle: 'experience_bottle', FireworksRocketEntity: 'firework_rocket', fireworks_rocket: 'firework_rocket',
  MinecartRideable: 'minecart', MinecartChest: 'chest_minecart', MinecartFurnace: 'furnace_minecart', MinecartTNT: 'tnt_minecart', MinecartHopper: 'hopper_minecart',
  MinecartSpawner: 'spawner_minecart', MinecartCommandBlock: 'command_block_minecart', commandblock_minecart: 'command_block_minecart',
  ThrownEgg: 'egg', FishingHook: 'fishing_bobber', LightningBolt: 'lightning_bolt', evocation_illager: 'evoker', vindication_illager: 'vindicator', illusion_illager: 'illusioner', evocation_fangs: 'evoker_fangs',
};
export const kinOf = (type: string): string => KIN[type] ?? type.toLowerCase();

const num = (v: unknown, or = 0): number => (typeof v === 'number' ? v : v === true ? 1 : or);
const bits = (b: Being, name = 'flags'): number => num(b.meta[name]);
/** A state by name or, from versions that number them, by number. */
const state = (v: unknown, names: readonly string[]): string => (typeof v === 'string' ? plain(v) : names[num(v)] ?? names[0]);

/** Animations that start and stop: the age they began at. */
class Clips {
  constructor(private readonly b: Being) {}
  start(name: string): void { this.b.view.clips[name] = this.b.ticks; }
  stop(...names: string[]): void { for (const n of names) this.b.view.clips[n] = STOPPED; }
  runs(name: string): boolean { return this.b.view.clips[name] >= 0; }
  while(on: boolean, name: string): void { if (!on) this.stop(name); else if (!this.runs(name)) this.start(name); }
}

/** Animations that belong to a pose of the metadata, started when the pose comes. `keep`: the others go on. */
function byPose(b: Being, clips: Record<string, string>, more?: (c: Clips, pose: string) => void, keep = false): Habit {
  const c = new Clips(b);
  let was = '';
  return {
    tick() {
      const pose = plain(b.meta.pose ?? 'standing');
      if (pose !== was) {
        if (!keep) c.stop(...Object.values(clips));
        if (clips[pose]) c.start(clips[pose]);
        was = pose;
      }
      more?.(c, pose);
    },
  };
}

/** Wings of a bird: they beat while it falls. */
const bird = (b: Being): Habit => {
  const flap = new Lag(), speed = new Lag();
  let force = 1;
  return {
    tick() {
      speed.to(max(0, min(1, speed.now + (b.onGround || b.mount ? -0.3 : 1.2))));
      if (!b.onGround && force < 1) force = 1;
      force *= 0.9;
      flap.to(flap.now + force * 2);
    },
    at(v, pt) { v.flap = flap.at(pt); v.flapSpeed = speed.at(pt); v.sitting = (bits(b) & 1) !== 0; },
  };
};

/** Slimes: flat when they land, long when they jump. */
const cube = (b: Being): Habit => {
  const squish = new Lag(), slow = b.kin === 'magma_cube' ? 0.9 : 0.6;
  let target = 0, ground = true;
  return {
    tick() {
      squish.to(squish.now + (target - squish.now) * 0.5);
      if (b.onGround && !ground) target = -0.5; else if (!b.onGround && ground) target = 1;
      ground = b.onGround;
      target *= slow;
    },
    at(v, pt) { v.squish = squish.at(pt); },
  };
};

/** Horses: 16 grazing, 32 on the hind legs, 64 the mouth open. */
const equine = (b: Being): Habit => {
  const graze = new Lag(), rear = new Lag(), mouth = new Lag();
  let wag = 0;
  return {
    tick() {
      const f = bits(b);
      if (Math.random() < 1 / 200) wag = 1;
      if (wag > 0 && ++wag > 8) wag = 0;
      const eats = (f & 16) !== 0, stands = (f & 32) !== 0;
      graze.to(eats ? min(1, graze.now + (1 - graze.now) * 0.4 + 0.05) : max(0, graze.now - graze.now * 0.4 - 0.05));
      if (stands) { graze.set(0); rear.to(min(1, rear.now + (1 - rear.now) * 0.4 + 0.05)); }
      else { const s = rear.now; rear.to(max(0, s + (0.8 * s * s * s - s) * 0.6 - 0.05)); }
      mouth.to((f & 64) !== 0 ? min(1, mouth.now + (1 - mouth.now) * 0.7 + 0.05) : max(0, mouth.now - mouth.now * 0.7 - 0.05));
    },
    at(v, pt) {
      v.graze = graze.at(pt); v.rear = rear.at(pt); v.chew = mouth.at(pt); v.tailFlick = wag > 0;
      v.chest = b.meta.chest === true;
      v.longEars = b.kin === 'donkey' || b.kin === 'mule' || b.facts.type === 'donkey' || b.facts.type === 'mule';
      v.saddled = !!b.gear.saddle || b.meta.saddled === true;
    },
  };
};

/** A mob whose blow the server tells as an event, and lasts `ticks`. */
const striker = (ticks: number, more?: (b: Being, v: View, pt: number) => void, events?: (s: { flower: number; stunned: number; roar: number }, status: number) => void) => (b: Being): Habit => {
  let left = 0;
  const s = { flower: 0, stunned: 0, roar: 0 };
  return {
    event(status) { if (status === 4) left = ticks; events?.(s, status); },
    tick() { if (left) left--; if (s.flower) s.flower--; if (s.stunned && !--s.stunned) s.roar = 20; else if (s.roar) s.roar--; },
    at(v, pt) {
      v.attack = left > 0 ? left - pt : 0; v.flower = s.flower; v.stunned = s.stunned > 0 ? s.stunned - pt : 0;
      v.roar = s.roar > 0 ? (20 - s.roar + pt) / 20 : 0;
      more?.(b, v, pt);
    },
  };
};

const wolf = (b: Being): Habit => {
  const roll = new Lag(), shake = new Lag();
  let wet = false, shaking = false;
  return {
    event(status) { if (status === 8) { shaking = true; shake.set(0); } else if (status === 56) { shaking = false; shake.set(0); } },
    tick() {
      roll.to(roll.now + ((b.meta.interested === true ? 1 : 0) - roll.now) * 0.4);
      if (b.inWater) { wet = true; if (shaking) { shaking = false; shake.set(0); } }
      else if ((wet || shaking) && shaking) { shake.to(shake.now + 0.05); if (shake.prev >= 2) { wet = shaking = false; shake.set(0); } }
    },
    at(v, pt) {
      v.headRoll = roll.at(pt) * 0.15 * PI; v.shake = shake.at(pt);
      v.sitting = (bits(b) & 1) !== 0; v.angry = b.facts.angry === true;
      const full = num(b.meta.max_health, 40), hurt = (full - num(b.meta.health, full)) / full;
      v.tail = v.angry ? 1.5393804 : (bits(b) & 4) !== 0 ? (0.55 - hurt * 0.4) * PI : PI / 5;
      v.wetShade = wet ? min(0.75 + v.shake / 2 * 0.25, 1) : 1;
    },
  };
};

const cat = (b: Being): Habit => {
  const lie = new Lag(), tail = new Lag(), relax = new Lag();
  return {
    tick() { lie.step(b.meta.is_lying === true, 0.15, 0.22); tail.step(b.meta.is_lying === true, 0.08, 0.13); relax.step(b.meta.relax_state_one === true, 0.1, 0.13); },
    at(v, pt) { v.lie = lie.at(pt); v.lieTail = tail.at(pt); v.relax = relax.at(pt); v.sitting = (bits(b) & 1) !== 0; },
  };
};

const fox = (b: Being): Habit => {
  const roll = new Lag();
  const low = new Lag();
  return {
    tick() {
      const f = bits(b);
      roll.to(roll.now + (((f & 8) !== 0 ? 1 : 0) - roll.now) * 0.4);
      low.to((f & 4) !== 0 ? min(5, low.now + 0.2) : 0);
    },
    at(v, pt) {
      const f = bits(b);
      v.headRoll = roll.at(pt) * 0.11 * PI; v.crouch = low.at(pt);
      v.sitting = (f & 1) !== 0; v.crouching = (f & 4) !== 0; v.pouncing = (f & 16) !== 0; v.sleeping = (f & 32) !== 0; v.stuck = (f & 64) !== 0;
    },
  };
};

const panda = (b: Being): Habit => {
  const sit = new Lag(), back = new Lag(), roll = new Lag();
  let rolling = 0;
  return {
    tick() {
      const f = bits(b);
      sit.step((f & 8) !== 0, 0.15, 0.19); back.step((f & 16) !== 0, 0.15, 0.19); roll.step((f & 4) !== 0, 0.15, 0.19);
      rolling = (f & 4) !== 0 ? rolling + 1 : 0;
      if (rolling > 32) rolling = 0;
    },
    at(v, pt) {
      const worried = b.facts.variant === 'worried';
      v.sit = sit.at(pt); v.onBack = back.at(pt); v.roll = v.baby ? 0 : roll.at(pt); v.sitting = (bits(b) & 8) !== 0;
      v.unhappy = num(b.meta.unhappy_counter) > 0; v.eating = num(b.meta.eat_counter) > 0;
      v.sneeze = (bits(b) & 2) !== 0 ? num(b.meta.sneeze_counter) : -1;
      v.scared = worried && b.storm === true;
      v.rolling = rolling > 0 ? rolling + pt : 0;
    },
  };
};

const guardian = (b: Being): Habit => {
  const spikes = new Lag(), tail = new Lag(), lasts = b.kin === 'elder_guardian' ? 60 : 80;
  let speed = 0, aim = 0;
  return {
    tick() {
      const moves = b.meta.moving === true;
      aim = b.aims ? min(lasts, aim + 1) : 0;
      if (!b.inWater) speed = 2;
      else if (moves) speed = speed < 0.5 ? 4 : speed + (0.5 - speed) * 0.1;
      else speed += (0.125 - speed) * 0.2;
      tail.to(tail.now + speed);
      spikes.to(!b.inWater ? Math.random() : moves ? spikes.now - spikes.now * 0.25 : spikes.now + (1 - spikes.now) * 0.06);
    },
    at(v, pt) {
      v.spikes = spikes.at(pt); v.swimTail = tail.at(pt); v.aim = b.aims ? aim + pt : 0;
      const at = b.aims ?? b.near;
      v.target = at ? [at.x - b.x, at.y + at.height * 0.9 - b.y - b.height / 2, at.z - b.z] : null;
    },
  };
};

const squid = (b: Being): Habit => {
  const arms = new Lag(), tilt = new Lag(), spin = new Lag();
  let beat = Math.random() * 2 * PI, turn = 0;
  const pace = 0.2 / (Math.random() + 1);
  return {
    event(status) { if (status === 19) beat = 0; },
    tick() {
      beat = min(2 * PI, beat + pace);
      if (b.inWater) {
        if (beat < PI) { const k = beat / PI; arms.to(sin(k * k * PI) * PI * 0.25); turn = k > 0.75 ? 1 : turn * 0.8; } else { arms.to(0); turn *= 0.99; }
        // the server does not say when a beat begins: the next one follows by itself
        if (beat >= 2 * PI && Math.random() < 0.1) beat = 0;
        spin.to(spin.now + PI * turn * 1.5 * DEG);
        const flat = Math.hypot(b.vx, b.vz);
        if (flat || b.vy) tilt.to(tilt.now + (-Math.atan2(flat, b.vy) - tilt.now) * 0.1);
      } else { arms.to(abs(sin(beat)) * PI * 0.25); tilt.to(tilt.now + (-PI / 2 - tilt.now) * 0.02); }
    },
    at(v, pt) { v.tentacles = arms.at(pt); v.tilt = tilt.at(pt); v.spinBody = spin.at(pt); },
  };
};

/** Between 0 and 1 in ten ticks, slow at both ends. */
class Fade {
  private readonly l = new Lag();
  constructor(private readonly ticks = 10) {}
  tick(on: boolean): void { this.l.step(on, 1 / this.ticks, 1 / this.ticks); }
  at(pt: number): number { return (1 - cos(PI * this.l.at(pt))) / 2; }
}
const axolotl = (b: Being): Habit => {
  const dead = new Fade(), wet = new Fade(), ground = new Fade(), moves = new Fade(), c = new Clips(b);
  let yaw = 0, pitch = 0;
  return {
    tick() {
      const plays = b.meta.playing_dead === true, stirs = b.view.moving || b.yaw !== yaw || b.pitch !== pitch;
      yaw = b.yaw; pitch = b.pitch;
      dead.tick(plays); wet.tick(!plays && b.inWater); ground.tick(!plays && !b.inWater && b.onGround); moves.tick(stirs);
      const way = plays ? 'play_dead' : b.inWater ? (stirs ? (b.onGround ? '' : 'swim') : b.onGround ? 'idle_on_ground_under_water' : 'idle_under_water') : stirs ? 'walk' : 'idle_on_ground';
      for (const n of ['swim', 'walk','idle_on_ground', 'idle_under_water', 'idle_on_ground_under_water', 'play_dead']) c.while(n === way, n);
    },
    at(v, pt) { v.playDead = dead.at(pt); v.wet = wet.at(pt); v.grounded = ground.at(pt); v.stirring = moves.at(pt); },
  };
};

const bee = (b: Being): Habit => {
  const roll = new Lag();
  return {
    tick() { roll.step((bits(b) & 2) !== 0, 0.2, 0.24); },
    at(v, pt) { v.roll = roll.at(pt); v.stinger = (bits(b) & 4) === 0; v.angry = b.facts.angry === true; },
  };
};

const allay = (b: Being): Habit => {
  const holds = new Lag(), spin = new Lag();
  let dance = 0;
  return {
    tick() {
      holds.step(!!b.gear.main, 0.2, 0.2);
      if (b.meta.dancing === true) { dance++; spin.step(dance % 55 < 15, 1 / 15, 1 / 15); } else { dance = 0; spin.set(0); }
    },
    at(v, pt) { v.holding = holds.at(pt); v.dancing = dance > 0; v.spinning = dance > 0 && dance % 55 < 15; v.spin = spin.at(pt); },
  };
};

const shulker = (b: Being): Habit => {
  const lid = new Lag();
  return {
    turnsBody: false,
    tick() { const to = num(b.meta.peek) / 100, d = to - lid.now; lid.to(lid.now + max(-0.05, min(0.05, d))); },
    at(v, pt) { v.peek = lid.at(pt); v.headY = PI - b.headYaw - v.bodyYaw; },
  };
};

const sheep = (b: Being): Habit => {
  let eats = 0;
  return {
    event(status) { if (status === 10) eats = 40; },
    tick() { if (eats) eats--; },
    at(v, pt) {
      v.eatDown = eats <= 0 ? 0 : eats >= 4 && eats <= 36 ? 1 : eats < 4 ? (eats - pt) / 4 : -(eats - 40 - pt) / 4;
      v.eatAngle = eats > 4 && eats <= 36 ? PI / 5 + 0.21991149 * sin((eats - 4 - pt) / 32 * 28.7) : eats > 0 ? PI / 5 : v.headX;
    },
  };
};

/** Rises and sinks in six ticks. */
const bear = (b: Being): Habit => {
  const up = new Lag();
  return { tick() { up.step(b.meta.standing === true, 1 / 6, 1 / 6); }, at(v, pt) { v.standUp = up.at(pt); } };
};
const goat = (b: Being): Habit => {
  let low = 0, on = false;
  return {
    event(status) { if (status === 58) on = true; else if (status === 59) on = false; },
    tick() { low = max(0, min(20, low + (on ? 1 : -2))); },
    at(v) { v.ram = low / 20 * (v.baby ? 52.5 : 30) * DEG; v.leftHorn = b.meta.has_left_horn !== false; v.rightHorn = b.meta.has_right_horn !== false; },
  };
};

const creeper = (b: Being): Habit => {
  const swell = new Lag();
  return {
    tick() { const dir = b.meta.is_ignited === true ? 1 : num(b.meta.swell_dir, -1); swell.to(max(0, min(30, swell.now + dir))); },
    at(v, pt) { v.swell = swell.at(pt) / 28; },
  };
};

const rabbit = (b: Being): Habit => {
  const c = new Clips(b);
  let left = 0, idle = 180, ground = true;
  return {
    event(status) { if (status === 1) left = 15; },
    tick() {
      // what the event tells of every hop shows in its way too
      if (!b.onGround && ground && !left) left = 15;
      ground = b.onGround;
      if (left) left--;
      if (idle-- <= 0) { idle = 180 + Math.floor(Math.random() * 40); c.start('idle_head_tilt'); }
      if (left) c.stop('idle_head_tilt');
      c.while(left > 0, 'hop');
      if (b.ticks - b.view.began('idle_head_tilt') > 60) c.stop('idle_head_tilt');
    },
    at(v, pt) { v.hop = left > 0 ? min(1, (15 - left + pt) / 15) : 0; },
  };
};

const camel = (b: Being): Habit => {
  const c = new Clips(b);
  let sits = false, since = 99, idle = 0, cooldown = 0;
  return {
    tick() {
      const now = b.is('sitting');
      if (now !== sits) { sits = now; since = b.ticks > 2 ? 0 : 99; } else since++;
      if (idle-- <= 0) { idle = 80 + Math.floor(Math.random() * 40); c.start('idle'); }
      if (b.meta.dash === true && !cooldown) cooldown = 55; else if (cooldown) cooldown--;
      if (sits) { c.stop('standup', 'dash'); c.while(since < 40, 'sit'); c.while(since >= 40, 'sit_pose'); }
      else { c.stop('sit', 'sit_pose'); c.while(b.meta.dash === true, 'dash'); c.while(since < 52, 'standup'); }
    },
    at(v, pt) { v.dashCooldown = max(0, cooldown - pt); },
  };
};

const ARMADILLO = ['idle', 'rolling', 'scared', 'unrolling'] as const;
const armadillo = (b: Being): Habit => {
  const c = new Clips(b);
  let was = '', at = 0;
  return {
    event(status) { if (status === 64) c.start('peek'); },
    tick() {
      const now = state(b.meta.armadillo_state, ARMADILLO);
      if (now !== was) { was = now; at = b.ticks; if (now === 'scared') b.view.clips.peek = b.ticks - 100; }
      c.while(now === 'rolling', 'roll_up'); c.while(now === 'unrolling', 'roll_out');
      if (now !== 'scared') c.stop('peek');
    },
    at(v) { const t = b.ticks - at; v.shell = was === 'scared' || (was === 'rolling' && t > 5) || (was === 'unrolling' && t < 26); },
  };
};

const SNIFFER = ['idling', 'feeling_happy', 'scenting', 'sniffing', 'searching', 'digging', 'rising'] as const;
const sniffer = (b: Being): Habit => {
  const c = new Clips(b), names: Record<string, string> = { feeling_happy: 'happy', scenting: 'sniff_sniff', sniffing: 'long_sniff', digging: 'dig', rising: 'stand_up' };
  let was = '';
  return {
    tick() { const now = state(b.meta.state, SNIFFER); if (now !== was) { was = now; c.stop(...Object.values(names)); if (names[now]) c.start(names[now]); } },
    at(v) { v.searching = was === 'searching'; },
  };
};

const GOLEM = ['idle', 'getting_item', 'getting_no_item', 'dropping_item', 'dropping_no_item'] as const;
const copperGolem = (b: Being): Habit => {
  const c = new Clips(b), names: Record<string, string> = { getting_item: 'interaction_get_item', getting_no_item: 'interaction_get_no_item', dropping_item: 'interaction_drop_item', dropping_no_item: 'interaction_drop_no_item' };
  let was = '', idle = 200;
  return {
    tick() {
      const now = state(b.meta.copper_golem_state, GOLEM);
      if (now !== was) { was = now; c.stop('idle', ...Object.values(names)); if (names[now]) c.start(names[now]); }
      if (now === 'idle' && idle-- <= 0) { idle = 200 + Math.floor(Math.random() * 40); c.start('idle'); }
    },
  };
};

const warden = (b: Being): Habit => {
  const poses = byPose(b, { emerging: 'emerge', digging: 'digging', roaring: 'roar', sniffing: 'sniff' }, undefined, true), c = new Clips(b), tendril = new Lag();
  return {
    event(status) { if (status === 4) { c.stop('roar'); c.start('attack'); } else if (status === 61) tendril.set(1); else if (status === 62) c.start('sonic_boom'); },
    tick() { poses.tick!(); tendril.step(false, 0, 0.1); },
    at(v, pt) { v.tendrils = tendril.at(pt); },
  };
};

const breeze = (b: Being): Habit => {
  let slid = false;
  return byPose(b, { shooting: 'shoot', inhaling: 'inhale', sliding: 'slide' }, (c, pose) => {
    if (slid && pose !== 'sliding') c.start('slide_back');
    slid = pose === 'sliding';
    c.while(pose === 'long_jumping', 'jump');
    c.while(true, 'idle');
  });
};

const creaking = (b: Being): Habit => {
  const c = new Clips(b);
  let attack = 0, struck = 0;
  return {
    event(status) { if (status === 4) attack = 15; else if (status === 66) struck = 8; },
    tick() { if (attack) attack--; if (struck) struck--; c.while(attack > 0, 'attack'); c.while(struck > 0, 'invulnerable'); c.while(b.meta.is_tearing_down === true, 'death'); },
    at(v) { v.frozenInPlace = b.meta.can_move === false; },
  };
};

const frog = (b: Being): Habit => byPose(b, { long_jumping: 'jump', croaking: 'croak', using_tongue: 'tongue' }, (c) => { c.while(b.inWater && !b.view.moving, 'idle_water'); });

const wither = (b: Being): Habit => ({
  at(v) { v.sideHeads = [v.headX, v.headY, v.headX, v.headY]; },
});

/** The dragon remembers its way: heights and yaws of the last 64 ticks. */
const dragon = (b: Being): Habit => {
  const heights = new Float64Array(64), yaws = new Float64Array(64), flap = new Lag();
  let at = -1, part = 0;
  const trail = (back: number): readonly [number, number] => {
    const i = at - back & 63, j = i - 1 & 63, k = 1 - part;
    // `back` ticks ago, between that tick and the one before
    return [heights[i] + (heights[j] - heights[i]) * k, yaws[i] + wrap(yaws[j] - yaws[i]) * k];
  };
  return {
    turnsBody: false,
    tick() {
      const yaw = PI - b.yaw;
      if (at < 0) { heights.fill(b.y); yaws.fill(yaw); at = 0; }
      at = at + 1 & 63;
      heights[at] = b.y; yaws[at] = yaw;
      const sits = SITTING_PHASES.has(num(b.meta.phase, 10));
      const pace = 0.2 / (Math.hypot(b.vx, b.vz) * 10 + 1) * 2 ** b.vy;
      flap.to(flap.now + (sits ? 0.1 : pace));
    },
    at(v, pt) { part = pt; v.wings = flap.at(pt); v.trail = trail; v.sitting = SITTING_PHASES.has(num(b.meta.phase, 10)); },
  };
};
const SITTING_PHASES = new Set([5, 6, 7]);

const armorStand = (b: Being): Habit => {
  const rest = { head_pose: [0, 0, 0], body_pose: [0, 0, 0], left_arm_pose: [-10, 0, -10], right_arm_pose: [-15, 0, 10], left_leg_pose: [-1, 0, -1], right_leg_pose: [1, 0, 1] };
  const out = new Float32Array(18);
  return {
    turnsBody: false,
    at(v) {
      const f = num(b.meta.client_flags);
      Object.entries(rest).forEach(([name, r], i) => { out.set((b.meta[name] as number[] | undefined) ?? r, i * 3); });
      v.stand = out; v.standArms = (f & 4) !== 0; v.standPlate = (f & 8) === 0;
    },
  };
};

const boat = (b: Being): Habit => {
  const left = new Lag(), right = new Lag(), tip = new Lag();
  let shaken = 0;
  return {
    turnsBody: false,
    tick() {
      left.to(b.meta.paddle_left === true ? left.now + PI / 8 : 0); right.to(b.meta.paddle_right === true ? right.now + PI / 8 : 0);
      shaken = max(0, min(1, shaken + (num(b.meta.bubble_time) > 0 ? 0.05 : -0.1)));
      tip.to(10 * sin(0.5 * b.ticks) * shaken);
    },
    // a paddle that rests lies as at the time 0
    at(v, pt) { v.paddleLeft = left.now ? left.at(pt) : 0; v.paddleRight = right.now ? right.at(pt) : 0; v.bubbles = tip.at(pt); },
  };
};

/** The server says how long the fuse still is, mostly in every tick; between, it burns by itself. */
/** On a cart it only burns once something has lit it, and is still otherwise. */
const tntCart = (): Habit => {
  let left = -1;
  return {
    turnsBody: false,
    event(id) { if (id === 10) left = 80; },
    tick() { if (left > 0) left--; },
    at(v, pt) { v.fuse = left < 0 ? -1 : max(0, left - pt + 1); },
  };
};
const tnt = (b: Being): Habit => {
  let said = 80, left = 80;
  return {
    turnsBody: false,
    tick() { const now = num(b.meta.fuse, 80); if (now !== said) said = left = now; else left--; },
    at(v, pt) { v.fuse = max(0, left - pt + 1); },
  };
};

/** An arrow trembles when it has hit something. */
const arrow = (b: Being): Habit => {
  let left = 0, flew = false;
  return {
    turnsBody: false,
    tick() { const moves = abs(b.vx) + abs(b.vy) + abs(b.vz) > 0.05; if (flew && !moves) left = 7; else if (left) left--; flew = moves; },
    at(v, pt) { v.tremble = max(0, left - pt); },
  };
};

const fangs = (b: Being): Habit => {
  let left = 22, bites = false;
  return { turnsBody: false, event(status) { if (status === 4) bites = true; }, tick() { if (bites) left--; }, at(v, pt) { v.bite = !bites ? 0 : left <= 2 ? 1 : 1 - (left - 2 - pt) / 20; } };
};

const simple = (at: (b: Being, v: View, pt: number) => void): ((b: Being) => Habit) => (b) => ({ at: (v, pt) => at(b, v, pt) });

const HABITS: Record<string, (b: Being) => Habit> = {
  chicken: bird, parrot: (b) => { const h = bird(b); return { ...h, at(v, pt) { h.at!(v, pt); v.dancing = b.meta.party === true; } }; },
  slime: cube, magma_cube: cube, sulfur_cube: cube,
  horse: equine, donkey: equine, mule: equine, skeleton_horse: equine, zombie_horse: equine,
  llama: simple((b, v) => { v.chest = b.meta.chest === true; }), trader_llama: simple((b, v) => { v.chest = b.meta.chest === true; }),
  camel, camel_husk: camel, strider: simple(() => {}),
  iron_golem: striker(10, undefined, (s, status) => { if (status === 11) s.flower = 400; else if (status === 34) s.flower = 0; }),
  ravager: striker(10, undefined, (s, status) => { if (status === 39) s.stunned = 40; }), hoglin: striker(10), zoglin: striker(10),
  wolf, cat, ocelot: cat, fox, panda, guardian, elder_guardian: guardian, squid, glow_squid: squid, axolotl, bee, allay, shulker, sheep, polar_bear: bear, goat,
  creeper, rabbit, armadillo, sniffer, copper_golem: copperGolem, warden, breeze, creaking, frog, wither, ender_dragon: dragon, armor_stand: armorStand,
  turtle: simple((b, v) => { v.egg = !v.baby && b.meta.has_egg === true; v.laying = b.meta.laying_egg === true; }),
  villager: simple((b, v) => { v.unhappy = num(b.meta.unhappy_counter) > 0; }), wandering_trader: simple((b, v) => { v.unhappy = num(b.meta.unhappy_counter) > 0; }),
  bat: (b) => { const c = new Clips(b), hangs = (): boolean => (bits(b) & 1) !== 0; return { tick() { c.while(hangs(), 'resting'); c.while(!hangs(), 'flying'); }, at(v) { v.sitting = hangs(); } }; },
  vex: simple((b, v) => { v.charging = (bits(b) & 1) !== 0; }),
  enderman: simple((b, v) => { v.carrying = b.meta.carry_state !== undefined && b.meta.carry_state !== null && b.meta.carry_state !== 0; v.screaming = b.meta.creepy === true; }),
  phantom: simple((b, v) => { v.wings = b.id * 3 + v.age; }),
  bogged: simple((b, v) => { v.sheared = b.meta.sheared === true; }),
  nautilus: simple((b, v) => { v.harness = !!b.gear.body; }), zombie_nautilus: simple((b, v) => { v.harness = !!b.gear.body; }), happy_ghast: simple((b, v) => { v.harness = !!b.gear.body; }),
  end_crystal: simple((b, v) => { v.bottom = b.meta.show_bottom !== false; }), tnt, tnt_minecart: tntCart, arrow, spectral_arrow: arrow, trident: arrow, evoker_fangs: fangs,
};

export function habitsOf(b: Being): Habit | undefined {
  const { kin } = b;
  if (/(^|_)(boat|raft)$/.test(kin)) return boat(b);
  return HABITS[kin]?.(b);
}
