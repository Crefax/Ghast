/**
 * What a pose looks at: one entity at one moment. being.ts and habits.ts fill it from what the server said and what the
 * client has to work out itself tick by tick (how far a tail has risen, when a hop began); the poses only read it.
 *
 * Angles are radians in the model's space, where y looks down: a positive `headX` looks down, a positive `headY` turns
 * to the model's own right. Animations that are started and stopped are the age they began at, NaN while they do not run.
 */
import type { Item } from '../../shared/protocol2.js';

/** What an arm does with what it holds. */
export type ArmPose =
  | 'empty' | 'item' | 'block' | 'bow' | 'trident' | 'crossbow_charge' | 'crossbow_hold' | 'spyglass' | 'horn' | 'brush' | 'spear';

/** Illagers and piglins have poses of their own. */
export type BodyPose = 'none' | 'crossed' | 'attacking' | 'spell' | 'bow' | 'crossbow_hold' | 'crossbow_charge' | 'celebrating' | 'admiring' | 'dancing';

export const STOPPED = NaN;

export class View {
  // ---- everything alive
  /** The walk: how far along, and how strong, 0..1. */
  pos = 0; speed = 0;
  /** Ticks, with the part of the present one. */
  age = 0;
  /** The head against the body. */
  headX = 0; headY = 0;
  /** The body's yaw as the game counts it (0 looks south, clockwise seen from above). */
  bodyYaw = 0;
  baby = false;
  /** Of lengths a pose adds: 0.5 for a baby. */
  ageScale = 1;
  inWater = false; onGround = true; moving = false;
  riding = false; ridden = false;
  crouching = false; sprinting = false; sitting = false; sleeping = false;
  aggressive = false; undead = false;
  /** Of the entity's number, for things that are different on each. */
  id = 0;
  /** The version: the minor of 1.x, else the major (8, 12, 16, 26). */
  era = 26;

  // ---- arms
  /** The blow: 0 none .. 1, and the arm that strikes. */
  swing = 0; swingLeft = false;
  /** How a blow goes: a spear stabs. */
  stab = false;
  leftHanded = false;
  right: ArmPose = 'empty'; left: ArmPose = 'empty';
  rightItem: Item | null = null; leftItem: Item | null = null;
  /** Uses the item in one hand: for how many ticks, and which arm. */
  using = false; useTicks = 0; useLeft = false;
  /** Ticks a crossbow needs to be drawn. */
  crossbowTicks = 25;
  body: BodyPose = 'none';
  /** A skeleton with a bow in its main hand. */
  archer = false;

  // ---- humanoids
  /** 0..1 lying in the water (or crawling). */
  swim = 0;
  gliding = false;
  /** Ticks in the air on wings; slows arms and legs of a glider: 1 and more. */
  glideTicks = 0; glideSlow = 1;
  /** An illusioner's. */
  hat = false;
  /** The hidden second skin of players, bits: 1 hat, 2 jacket, 4 left sleeve, 8 right sleeve, 16 left leg, 32 right leg. */
  hiddenParts = 0; spectator = false;
  capeLean = 0; capeSide = 0; capeFlap = 0;
  wingX = 0.2617994; wingY = 0; wingZ = -0.2617994;
  /** An armour stand's: head, body, left arm, right arm, left leg, right leg, x y z each. */
  stand: ArrayLike<number> | null = null;
  standArms = false; standPlate = true;
  carrying = false;
  /** An enderman that was looked at. */
  screaming = false;

  // ---- animals
  /** A sheep's head on its way to the grass (0..1) and its angle. */
  eatDown = 0; eatAngle = 0;
  /** Horses: grazing, on the hind legs, moving the mouth; the tail strikes. */
  graze = 0; rear = 0; chew = 0; tailFlick = false;
  chest = false; saddled = false; longEars = false;
  /** Wears something on the body (a harness, a nautilus's armour). */
  harness = false;
  /** Bears. */
  standUp = 0;
  /** Goats. */
  ram = 0; leftHorn = true; rightHorn = true;
  /** Pandas; `rolling`: ticks of a roll. */
  sit = 0; onBack = 0; roll = 0; rolling = 0; unhappy = false; /** Ticks of a sneeze, -1: none. */ sneeze = -1; eating = false; scared = false;
  /** Wolves: the tail's angle, the head on one side; shaking the water off, 0..2. */
  tail = 0.62831855; headRoll = 0; shake = 0; wetShade = 1;
  angry = false;
  /** Cats. */
  lie = 0; lieTail = 0; relax = 0;
  /** Foxes. */
  crouch = 0; pouncing = false; stuck = false;
  /** Birds: the wings. */
  flap = 0; flapSpeed = 0;
  /** On a shoulder. */
  perched = false;
  dancing = false;
  /** Turtles. */
  egg = false; laying = false;
  /** Rabbits: 0..1 of a hop. */
  hop = 0;
  /** Squids (and how the body lies) and guardians. */
  tentacles = 0; tilt = 0; spinBody = 0; spikes = 0; swimTail = 0;
  /** What a guardian looks at, in blocks from its eye; null: nothing. */
  target: readonly [number, number, number] | null = null;
  /** Ticks its beam has been on somebody. */
  aim = 0;
  /** Axolotls. */
  playDead = 0; wet = 0; grounded = 1; stirring = 0;
  /** Bees, allays. */
  stinger = true; holding = 0; spin = 0; spinning = false;
  /** Llamas, camels, … */
  dashCooldown = 0;
  /** Armadillos in their shell. */
  shell = false;
  /** Sniffers. */
  searching = false;

  // ---- monsters
  /** Slimes: how squashed. Creepers: how swollen, 0..1 and a bit. */
  squish = 0; swell = 0;
  /** Shulkers: how open. */
  peek = 0;
  /** Iron golems, ravagers, hoglins: ticks an attack still lasts. */
  attack = 0; flower = 0; stunned = 0; roar = 0;
  charging = false;
  /** Phantoms, dragons. */
  wings = 0;
  /** The dragon's way: heights and yaws of the last ticks (sim.ts). */
  trail: ((back: number) => readonly [y: number, yaw: number]) | null = null;
  tendrils = 0;
  /** The wither's side heads: x, y of the right and the left one. */
  sideHeads: readonly [number, number, number, number] = [0, 0, 0, 0];
  frozenInPlace = false;
  sheared = false;

  // ---- things
  paddleLeft = 0; paddleRight = 0;
  /** A boat over a bubble column: how far it tips, degrees. */
  bubbles = 0;
  /** Ticks until TNT goes off. */
  fuse = 80;
  /** Chests, shulker boxes: how open. */
  open = 0;
  /** Bells: ticks since the stroke, and the side (2 north .. 5 east) or -1. */
  ring = 0; ringSide = -1;
  /** Books. */
  flip1 = 0; flip2 = 0;
  /** Arrows that just hit. */
  tremble = 0;
  bite = 0;
  /** Banners: 0..1 of a wave. */
  wave = 0;
  bottom = true;

  /** Started animations by the clip's name: the age they began at. */
  readonly clips: Record<string, number> = {};
  began(clip: string): number { return this.clips[clip] ?? STOPPED; }
}
