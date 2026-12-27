/**
 * One entity on the page: what the server said of it, and what the client works out itself on every tick: how far the
 * walk has come, which way the body turns after the head, the blow, the fall. What only some have (a tail that rises, a
 * lid that opens) is in habits.ts. `at` puts it all into the `View` the poses read.
 */
import type { EntityLook } from '../../shared/entity-data.js';
import { EFLAG, KIND } from '../../shared/protocol.js';
import type { EntityMeta, Equipment, Item } from '../../shared/protocol2.js';
import { nameOf, type Facts } from './facts.js';
import { habitsOf, kinOf, type Habit } from './habits.js';
import { Lag, wrap } from './lag.js';
import type { Outfit } from './outfit.js';
import type { Track } from './rails.js';
import { armPoses, plain, swingOf } from './uses.js';
import { View } from './view.js';

const { PI } = Math, DEG = PI / 180;
export const HURT_TICKS = 10, DEATH_TICKS = 20;
/** A dragon takes its time. */
const DRAGON_DEATH = 200;
/** Flags ESTATE has only in revision 2, beside `EFLAG`: the outline, and flying with an elytra. */
export const GLOW = 64, GLIDE = 128;
/** `to`, but at most `max` away from `from`: how far a body lets its head turn. */
const within = (from: number, to: number, max: number): number => to - Math.max(-max, Math.min(max, wrap(to - from)));

export class Being {
  // ---- from the server
  meta: EntityMeta = {};
  gear: Equipment = {};
  /** `EFLAG` of protocol.ts. */
  flags = 0;
  skin?: string; cape?: string; slim = false;
  /** The texture of the skin its UUID has, of a player without one of its own. */
  standard?: string;
  /** Its shape; undefined: nobody knows it. */
  look: EntityLook | undefined;
  /** For the conditions of textures (facts.ts), worked out again when `meta` or `gear` change. */
  facts: Facts = {};
  /** What it is drawn with (outfit.ts), null when that has to be worked out (again). */
  outfit: Outfit | null = null;
  /** The name of 26.x for what it is. */
  readonly kin: string;

  // ---- where it is in this picture; angles in the wire's way (protocol.ts)
  x = 0; y = 0; z = 0; yaw = 0; pitch = 0; headYaw = 0;
  /** What it rides, and whether something rides it. */
  mount: Being | null = null; ridden = false;
  /** The boat it sits in, and how far it is turned there, radians (animals stand across a full one). */
  boat: Being | null = null; across = 0;
  /** Rides something nobody named (the bot). */
  seated = false;
  /** Its fishing line is out; of a float: whose it is. */
  casts = false; owner: Being | null = null;
  /** Whom a guardian aims at, and whom it looks at else (the bot). */
  aims: Being | null = null; near: Being | null = null;
  /** Goes up with every change of what the server says of it. */
  changes = 0;
  /** The rail a minecart is on. */
  track: Track | null = null;
  /** The block it is in is water; it thunders. */
  inWater = false; storm = false;
  /** In a bed: the angle its head end lies at (radians; west 0, south 90°, east 180°, north 270°), when the block is known. */
  bed?: number;
  /** Block and sky light, 0..15, and the block they are of. */
  block = 0; sky = 15;
  litX = NaN; litY = NaN; litZ = NaN;

  // ---- the client's own reckoning
  readonly view = new View();
  ticks = 0;
  readonly body = new Lag();
  private readonly swim = new Lag(); private readonly speed = new Lag(); private readonly blow = new Lag();
  private pos = 0;
  /** Its way in the last tick, blocks. */
  vx = 0; vy = 0; vz = 0;
  private lastX = NaN; private lastY = 0; private lastZ = 0;
  private level = 0;
  hurt = 0; death = 0;
  /** Removed by the server while it falls: gone when it lies. */
  gone = false;
  private striking = false; private blowAt = -1; private blowTicks = 6; private blowLeft = false; private stab = false;
  private use = 0; private glide = 0;
  private headStill = 0; private lastHead = 0;
  private readonly habit: Habit | undefined;
  private readonly cloak = { x: new Lag(), y: new Lag(), z: new Lag(), bob: new Lag(), way: new Lag() };
  private readonly wing = { x: new Lag(PI / 12), y: new Lag(), z: new Lag(-PI / 12) };

  /** `era`: the version, the minor of 1.x or the major (8, 12, 16, 26); `data`: of the spawn message. */
  constructor(readonly id: number, readonly kind: number, readonly type: string, readonly era: number, public width = 0.6, public height = 1.8, readonly data = 0, public uuid = '') {
    this.kin = kinOf(plain(type));
    this.view.id = id; this.view.era = era; this.view.undead = this.kin === 'zombified_piglin';
    this.habit = habitsOf(this);
  }

  get player(): boolean { return this.kind === KIND.PLAYER || this.kin === 'mannequin'; }
  /** Moves by itself: as a mount it turns its rider's body along. */
  get alive(): boolean { return this.kind === KIND.MOB || this.kind === KIND.PLAYER; }
  get baby(): boolean { return this.meta.baby === true; }
  get invisible(): boolean { return (this.flags & EFLAG.INVISIBLE) !== 0; }
  get burning(): boolean { return (this.flags & EFLAG.FIRE) !== 0; }
  get onGround(): boolean { return this.level >= 2; }
  /** Slimes and phantoms. */
  get size(): number { const s = Number(this.meta.size ?? NaN); return s === s ? s : this.kin === 'phantom' ? 0 : 1; }
  get upsideDown(): boolean { const n = this.player ? this.meta.name : nameOf(this); return (n === 'Dinnerbone' || n === 'Grumm') && (!this.player || showsCape(this)); }
  /** The attribute `scale` (from 1.20.5 on). */
  get scale(): number { return typeof this.meta.scale === 'number' ? this.meta.scale : 1; }
  /** Ticks since an armour stand was hit. */
  get wobble(): number { return this.hurt > 0 ? HURT_TICKS - this.hurt : 99; }
  /** Eye height of the kind when it stands. */
  get standingEyes(): number { return this.player ? 1.62 : 1.74; }
  /** Has this pose; before 1.14 the flags say so. */
  is(pose: string): boolean {
    const said = this.meta.pose;
    if (said !== undefined) return plain(said) === pose;
    switch (pose) {
      case 'sleeping': return (this.flags & EFLAG.SLEEP) !== 0;
      case 'sneaking': return (this.flags & EFLAG.SNEAK) !== 0;
      case 'fall_flying': return (this.flags & GLIDE) !== 0;
      default: return false;
    }
  }
  /** Ticks from its death to its end. */
  get dying(): number { return this.kin === 'ender_dragon' ? DRAGON_DEATH : DEATH_TICKS; }
  /** Has the glowing outline. */
  get glowing(): boolean { return (this.flags & GLOW) !== 0; }
  get leftHanded(): boolean { const m = this.meta.player_main_hand; return m === 0 || m === 'left' || (Number(this.meta.mob_flags ?? 0) & 2) !== 0; }
  /** (1.12.2 has a switch of its own for illagers, zombies and skeletons) */
  get aggressive(): boolean { return (Number(this.meta.mob_flags ?? 0) & 4) !== 0 || this.meta.aggressive === true || this.meta.arms_raised === true; }
  /** The hand in use is the off hand. */
  private get offHand(): boolean { return (Number(this.meta.living_entity_flags ?? 0) & 2) !== 0; }
  /** The stack in use, if any. */
  get inUse(): Item | undefined { return this.flags & EFLAG.USE ? (this.offHand ? this.gear.off : this.gear.main) : undefined; }

  /** A blow with the arm; one that has just begun goes on. */
  strike(offHand = false): void {
    if (this.striking && this.blowAt >= 0 && this.blowAt < this.blowTicks / 2) return;
    const how = swingOf(offHand ? this.gear.off : this.gear.main, this.era);
    this.striking = true; this.blowAt = -1; this.blowTicks = how.ticks; this.stab = how.stab; this.blowLeft = offHand !== this.leftHanded;
  }

  /** An entity event of the game by its number (a blow of an iron golem, a sheep that eats). */
  event(status: number): void { this.habit?.event?.(status); }

  /** One game tick at the place it has now. */
  tick(): void {
    if (this.lastX !== this.lastX) {
      this.lastX = this.x; this.lastY = this.y; this.lastZ = this.z;
      this.body.set(PI - this.yaw); this.lastHead = PI - this.headYaw;
      const { cloak: c } = this;
      c.x.set(this.x); c.y.set(this.y); c.z.set(this.z);
    }
    this.ticks++;
    this.vx = this.x - this.lastX; this.vy = this.y - this.lastY; this.vz = this.z - this.lastZ;
    this.lastX = this.x; this.lastY = this.y; this.lastZ = this.z;
    this.level = Math.abs(this.vy) < 0.003 ? this.level + 1 : 0;
    if (this.striking && ++this.blowAt >= this.blowTicks) { this.striking = false; this.blowAt = -1; }
    this.blow.to(this.striking ? this.blowAt / this.blowTicks : 0);
    this.tickBody();
    // the walk; a rider's and a corpse's legs hang
    const flat = Math.hypot(this.vx, this.vz);
    if (this.mount || this.seated || this.death) { this.speed.set(0); this.pos = 0; }
    else { this.speed.to(this.speed.now + (Math.min(1, flat * 4) - this.speed.now) * 0.4); this.pos += this.speed.now; }
    if (this.hurt > 0) this.hurt--;
    if (this.death > 0 && this.death < this.dying) this.death++;
    this.use = this.flags & EFLAG.USE ? this.use + 1 : 0;
    this.swim.step(this.is('swimming'), 0.09, 0.09);
    this.glide = this.is('fall_flying') ? this.glide + 1 : 0;
    if (this.player || this.gear.chest) this.tickCloak(flat);
    this.habit?.tick?.();
  }

  private tickBody(): void {
    const { body, vx, vz, era } = this, facing = PI - this.yaw, head = PI - this.headYaw, moved = vx * vx + vz * vz;
    if (this.habit?.turnsBody === false) { body.to(facing); return; }
    let to = body.now;
    if (this.player) {
      // the body follows the walk (backwards it still faces forward, from 1.9 on), or the look while it strikes
      if (moved > 0.0025000002) {
        const way = Math.atan2(vz, vx) - PI / 2, off = Math.abs(wrap(facing - way));
        to = era >= 9 && off > 95 * DEG ? way - PI : way;
      }
      if (this.blow.now > 0) to = facing;
      const max = (era >= 26 ? 50 : 75) * DEG;
      to = within(body.now + wrap(to - body.now) * 0.3, facing, max);
      const left = wrap(facing - to);
      if (era < 26 && Math.abs(left) > 50 * DEG) to += left * 0.2;
    } else if (moved > 2.5e-7) { to = facing; this.lastHead = head; this.headStill = 0; }
    else if (Math.abs(wrap(head - this.lastHead)) > 15 * DEG) { this.lastHead = head; this.headStill = 0; to = within(body.now, head, 75 * DEG); }
    // a head that has been turned for a while takes the body along
    else if (++this.headStill > 10) to = within(body.now, head, 75 * DEG * (1 - Math.min(1, (this.headStill - 10) / 10)));
    body.to(body.now + wrap(to - body.now));
  }

  /** The cape's end trails behind by a quarter of the way in every tick; wings go three tenths of theirs. */
  private tickCloak(flat: number): void {
    const { cloak: c, wing: w } = this;
    for (const [l, at] of [[c.x, this.x], [c.y, this.y], [c.z, this.z]] as const) if (Math.abs(at - l.now) > 10) l.set(at); else l.to(l.now + (at - l.now) * 0.25);
    c.bob.to(c.bob.now + ((this.onGround && !this.death ? Math.min(0.1, flat) : 0) - c.bob.now) * 0.4);
    c.way.to(c.way.now + flat * 0.6);
    let x = PI / 12, y = 0, z = -PI / 12;
    if (this.glide) {
      const v = Math.hypot(this.vx, this.vy, this.vz), spread = this.vy < 0 && v > 0 ? 1 - Math.pow(-this.vy / v, 1.5) : 1;
      x += (PI / 9 - x) * spread; z += (-PI / 2 - z) * spread;
    } else if (this.is('sneaking')) { x = PI * 2 / 9; y = 0.08726646; z = -PI / 4; }
    w.x.to(w.x.now + (x - w.x.now) * 0.3); w.y.to(w.y.now + (y - w.y.now) * 0.3); w.z.to(w.z.now + (z - w.z.now) * 0.3);
  }

  /** The view at a moment between two ticks. */
  at(pt: number): View {
    const v = this.view, { baby } = this, head = PI - this.headYaw;
    v.age = this.ticks + pt;
    v.baby = baby; v.ageScale = baby ? 0.5 : 1;
    let body = this.body.turn(pt);
    if (this.mount?.alive) {
      // on a living mount it turns with that one, as far as the head lets it
      const diff = Math.max(-85 * DEG, Math.min(85 * DEG, wrap(head - this.mount.body.turn(pt))));
      body = head - diff + (Math.abs(diff) > 50 * DEG ? diff * 0.2 : 0);
    }
    v.bodyYaw = body;
    v.headX = -this.pitch; v.headY = wrap(head - body);
    if (this.boat && this.mount) {
      // one faces where the boat goes, and looks at most over the shoulder
      const ahead = PI - this.boat.yaw;
      v.bodyYaw = ahead + this.across; v.headY = Math.max(-105 * DEG, Math.min(105 * DEG, wrap(head - ahead)));
    }
    v.speed = Math.min(1, this.speed.at(pt));
    v.pos = (this.pos - this.speed.now * (1 - pt)) * (baby ? 3 : 1);
    v.riding = !!this.mount || this.seated; v.ridden = this.ridden;
    v.crouching = this.is('sneaking'); v.sprinting = (this.flags & EFLAG.SPRINT) !== 0; v.sleeping = this.is('sleeping');
    v.inWater = this.inWater; v.onGround = this.onGround;
    v.moving = this.vx * this.vx + this.vz * this.vz > 1e-7;
    v.aggressive = this.aggressive; v.leftHanded = this.leftHanded;
    let d = this.blow.now - this.blow.prev;
    if (d < 0) d += 1; // the last tick of a blow runs on to its end
    v.swing = (this.blow.prev + d * pt) % 1;
    v.swingLeft = this.blowLeft; v.stab = this.stab;
    v.swim = this.swim.at(pt); v.gliding = this.glide > 0; v.glideTicks = this.glide > 0 ? this.glide + pt : 0;
    const fast = (this.vx ** 2 + this.vy ** 2 + this.vz ** 2) / 0.2;
    v.glideSlow = v.gliding ? Math.max(1, fast * fast * fast) : 1;
    v.rightItem = (v.leftHanded ? this.gear.off : this.gear.main) ?? null;
    v.leftItem = (v.leftHanded ? this.gear.main : this.gear.off) ?? null;
    v.using = (this.flags & EFLAG.USE) !== 0; v.useTicks = v.using ? this.use + pt : 0; v.useLeft = this.offHand !== v.leftHanded;
    armPoses(this, v, this.offHand);
    if (this.player || this.gear.chest) this.trailing(v, pt);
    const shown = this.meta.player_mode_customisation;
    v.hiddenParts = this.player && typeof shown === 'number' ? SKIN_BITS.reduce((n, bit, i) => (shown & bit ? n : n | 1 << i), 0) : 0;
    this.habit?.at?.(v, pt);
    return v;
  }

  /** Cape and wings. */
  private trailing(v: View, pt: number): void {
    const { cloak: c, wing: w } = this;
    const dx = c.x.at(pt) - this.x, dy = c.y.at(pt) - this.y, dz = c.z.at(pt) - this.z, fx = Math.sin(v.bodyYaw), fz = -Math.cos(v.bodyYaw);
    v.capeFlap = Math.max(-6, Math.min(32, dy * 10)) + Math.sin(c.way.at(pt) * 6) * 32 * c.bob.at(pt);
    v.capeLean = Math.max(0, Math.min(150, (dx * fx + dz * fz) * 100 * (1 - Math.min(1, v.glideTicks ** 2 / 100))));
    v.capeSide = Math.max(-20, Math.min(20, (dx * fz - dz * fx) * 100));
    v.wingX = w.x.at(pt); v.wingY = w.y.at(pt); v.wingZ = w.z.at(pt);
  }
}

/** The bits of a player's skin settings (1 is the cape) in the order of `View.hiddenParts`: hat, jacket, sleeves, legs. */
const SKIN_BITS = [64, 2, 4, 8, 16, 32];
/** Whether a player shows its cape. */
export const showsCape = (b: Being): boolean => { const s = b.meta.player_mode_customisation; return typeof s !== 'number' || (s & 1) !== 0; };
