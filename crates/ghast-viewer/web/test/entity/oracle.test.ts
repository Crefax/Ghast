/**
 * The page's poses against those of the real client's models, in random states. Runs only with both files at hand (they
 * hold the client's geometry, so they are not in the repository):
 *   VIEWER_POSES=<what tests/java/PoseTables.java wrote>   VIEWER_ENTITIES=<the `entities` file of the same version>
 */
import fs from 'node:fs';
import { describe, expect, it } from 'vitest';
import type { EntitiesFile, EntityLook, Part } from '../../src/shared/entity-data.js';
import type { Being } from '../../src/render/entity/being.js';
import { NOTHING, player } from '../../src/render/entity/clips.js';
import { mat34, scale, translate } from '../../src/render/entity/m34.js';
import { FEET, place } from '../../src/render/entity/place.js';
import { POSES, poseName, unknown } from '../../src/render/entity/poses/index.js';
import { Rig } from '../../src/render/entity/rig.js';
import { View, type ArmPose, type BodyPose } from '../../src/render/entity/view.js';

const FILE = process.env.VIEWER_POSES ?? '', DATA = process.env.VIEWER_ENTITIES ?? '';
const DEG = Math.PI / 180;

type State = Record<string, any>;
type Row = [x: number, y: number, z: number, rx: number, ry: number, rz: number, sx: number, sy: number, sz: number, visible: number, bare: number];
/** What a renderer does to the whole model before it stands on its feet. */
interface Turned { renderer: string; state: State; matrix: number[] }
interface Line { pose: string; layer: string; state: State; rest?: Array<[name: string, parent: number, ...Row]>; out: Row[] }

const ARMS: Record<string, ArmPose> = { bow_and_arrow: 'bow', throw_trident: 'trident', toot_horn: 'horn' };
const BODIES: Record<string, BodyPose> = {
  spellcasting: 'spell', bow_and_arrow: 'bow', attacking_with_melee_weapon: 'attacking', admiring_item: 'admiring', default: 'none', neutral: 'none',
};
/** The client's names for the animations that start and stop, where they are not `<our name>AnimationState`. */
const CLIPS: Record<string, string> = {
  idleHeadTilt: 'idle_head_tilt', sitUp: 'standup', sitPose: 'sit_pose', rollOut: 'roll_out', rollUp: 'roll_up', swimIdle: 'idle_water', diggingAnimationState: 'digging', invulnerability: 'invulnerable',
  fly: 'flying', rest: 'resting', idleOnGround: 'idle_on_ground', idleUnderWater: 'idle_under_water', idleUnderWaterOnGround: 'idle_on_ground_under_water', playDead: 'play_dead',
  feelingHappy: 'happy', scenting: 'sniff_sniff', sniffing: 'long_sniff', rising: 'stand_up', sonicBoom: 'sonic_boom', slideBack: 'slide_back', longJump: 'jump',
  interactionGetItem: 'interaction_get_item', interactionGetNoItem: 'interaction_get_no_item', interactionDropItem: 'interaction_drop_item', interactionDropNoItem: 'interaction_drop_no_item', swimAnimation: 'swim',
};

/** The client's state in the words of the page. */
function view(pose: string, s: State): View {
  const v = new View(), n = (k: string, or = 0): number => (typeof s[k] === 'number' ? s[k] : or), yes = (k: string): boolean => s[k] === true;
  v.pos = n('walkAnimationPos'); v.speed = n('walkAnimationSpeed'); v.age = n('ageInTicks'); v.headX = n('xRot') * DEG; v.headY = n('yRot') * DEG;
  v.ageScale = n('ageScale', 1); v.baby = yes('isBaby'); v.inWater = yes('isInWater'); v.id = n('entityId');
  v.leftHanded = s.mainArm === 'left';
  const arm = (p: string | undefined): ArmPose => ARMS[p ?? ''] ?? ((p ?? 'empty') as ArmPose), side = (hand: string): boolean => (hand === 'off_hand') !== v.leftHanded;
  v.right = arm(s.rightArmPose); v.left = arm(s.leftArmPose);
  v.swing = s.currentSwing ? n('swingAnimation') : 0; v.swingLeft = side(s.currentSwing);
  v.using = yes('isUsingItem'); v.useTicks = n('ticksUsingItem'); v.useLeft = side(s.useItemHand); v.crossbowTicks = n('maxCrossbowChargeDuration', 25) || 25;
  v.swim = n('swimAmount'); v.gliding = yes('isFallFlying'); v.glideSlow = n('speedValue', 1); v.crouching = yes('isCrouching'); v.riding = s.isRiding ?? yes('isPassenger'); v.archer = yes('isHoldingBow');
  v.aggressive = yes('isAggressive'); v.wingX = n('elytraRotX'); v.wingY = n('elytraRotY'); v.wingZ = n('elytraRotZ');
  v.capeLean = n('capeLean'); v.capeSide = n('capeLean2'); v.capeFlap = n('capeFlap');
  v.hiddenParts = ['showHat', 'showJacket', 'showLeftSleeve', 'showRightSleeve', 'showLeftPants', 'showRightPants'].reduce((b, k, i) => (s[k] === false ? b | 1 << i : b), 0);
  if (s.armPose) v.body = BODIES[s.armPose] ?? s.armPose;
  if (s.headPose) v.stand = [s.headPose, s.bodyPose, s.leftArmPose, s.rightArmPose, s.leftLegPose, s.rightLegPose].flat();
  v.standArms = yes('showArms'); v.standPlate = yes('showBasePlate');
  // an armour stand's own yaw turns its plate back
  if (pose === 'armor_stand') v.bodyYaw = n('yRot') * DEG;
  v.eatDown = n('headEatPositionScale'); v.eatAngle = n('headEatAngleScale'); v.graze = n('eatAnimation'); v.rear = n('standAnimation'); v.chew = n('feedingAnimation'); v.tailFlick = yes('animateTail');
  v.chest = yes('hasChest'); v.ridden = yes('isRidden'); v.standUp = n('standScale'); v.ram = n('rammingXHeadRot'); v.leftHorn = s.hasLeftHorn !== false; v.rightHorn = s.hasRightHorn !== false;
  v.sit = n('sitAmount'); v.onBack = n('lieOnBackAmount'); v.roll = n('rollAmount'); v.unhappy = yes('isUnhappy'); v.sneeze = yes('isSneezing') ? n('sneezeTime') : -1; v.spectator = yes('isSpectator'); v.eating = yes('isEating'); v.scared = yes('isScared');
  v.tail = n('tailAngle'); v.headRoll = n('headRollAngle'); v.shake = n('shakeAnim'); v.angry = yes('isAngry'); v.sitting = yes('isSitting') || yes('isResting'); v.sprinting = yes('isSprinting'); v.sleeping = yes('isSleeping');
  v.lie = n('lieDownAmount'); v.lieTail = n('lieDownAmountTail'); v.relax = n('relaxStateOneAmount'); v.crouch = n('crouchAmount'); v.pouncing = yes('isPouncing'); v.stuck = yes('isFaceplanted');
  v.flap = n('flap'); v.flapSpeed = n('flapSpeed');
  if (pose === 'parrot') { v.flapSpeed = n('flapAngle'); v.dancing = s.pose === 'party'; v.sitting = s.pose === 'sitting'; v.onGround = s.pose !== 'flying'; v.perched = s.pose === 'on_shoulder'; }
  else v.onGround = s.isOnGround ?? s.isOnLand ?? true;
  if (pose.includes('turtle')) v.inWater = !v.onGround;
  v.egg = yes('hasEgg'); v.laying = yes('isLayingEgg'); v.hop = n('jumpCompletion'); v.tentacles = n('tentacleAngle'); v.spikes = n('spikesAnimation'); v.swimTail = n('tailAnimation'); v.moving = yes('isMoving');
  v.playDead = n('playingDeadFactor'); v.wet = n('inWaterFactor'); v.grounded = n('onGroundFactor'); v.stirring = n('movingFactor');
  v.stinger = s.hasStinger !== false; v.holding = n('holdingAnimationProgress'); v.spin = n('spinningProgress'); v.spinning = yes('isSpinning'); if (s.isDancing) v.dancing = true;
  v.dashCooldown = n('jumpCooldown'); v.shell = yes('isHidingInShell'); v.searching = yes('isSearching'); v.squish = n('squish'); v.peek = n('peekAmount');
  v.attack = n('attackTicksRemaining') || n('attackAnimationRemainingTicks'); v.flower = n('offerFlowerTick'); v.stunned = n('stunnedTicksRemaining'); v.roar = n('roarAnimation');
  v.charging = yes('isCharging'); v.wings = n('flapTime'); v.tendrils = n('tendrilAnimation'); v.frozenInPlace = s.canMove === false; v.sheared = yes('isSheared'); v.screaming = yes('isCreepy');
  if (s.xHeadRots) v.sideHeads = [s.xHeadRots[0] * DEG, (s.yHeadRots[0] - s.bodyRot) * DEG, s.xHeadRots[1] * DEG, (s.yHeadRots[1] - s.bodyRot) * DEG];
  if (pose === 'shulker') v.headY = (s.yHeadRot - s.yBodyRot) * DEG;
  if (pose === 'frog') v.inWater = yes('isSwimming');
  v.paddleLeft = n('rowingTimeLeft'); v.paddleRight = n('rowingTimeRight'); v.tremble = n('shake'); v.bite = n('biteProgress'); v.bottom = s.showsBottom !== false;
  if (pose === 'witch' && s.isHoldingItem) v.rightItem = { id: 'minecraft:potion' };
  for (const [k, from] of Object.entries(s)) {
    const name = CLIPS[k] ?? CLIPS[k.replace(/AnimationState$/, '')] ?? k.replace(/AnimationState$/, '');
    if (typeof from === 'number' && (k.endsWith('AnimationState') || /^(idle|slide|slideBack|longJump|shoot|inhale|interaction\w+|swimAnimation)$/.test(k))) v.clips[name] = from;
  }
  if (s.flightHistory) {
    const at = (back: number): readonly [number, number] => s.flightHistory[63 - back], k = 1 - s.partialTicks;
    v.trail = (back) => {
      const [y, yaw] = at(back), [y0, yaw0] = at(back + 1), turn = ((((yaw0 - yaw + 180) % 360) + 360) % 360) - 180;
      return [y + (y0 - y) * k, (yaw + turn * k) * DEG];
    };
    // it comes down on its egg: the page does not know how far that is
    v.sitting = yes('isSitting');
  }
  if (pose === 'sniffer' && typeof s.diggingAnimationState === 'number') v.clips.dig = s.diggingAnimationState;
  return v;
}

/** A turn as the nine numbers of its matrix: the same turn can have different angles. */
function matrix(rx: number, ry: number, rz: number): number[] {
  const cx = Math.cos(rx), sx = Math.sin(rx), cy = Math.cos(ry), sy = Math.sin(ry), cz = Math.cos(rz), sz = Math.sin(rz);
  return [cz * cy, cz * sy * sx - sz * cx, cz * sy * cx + sz * sx, sz * cy, sz * sy * sx + cz * cx, sz * sy * cx - cz * sx, -sy, cy * sx, cy * cx];
}

const BEDS: Record<string, number> = { south: 90, west: 0, north: 270, east: 180, up: 0, down: 0 };
const SHIVERING_BONES = new Set(['skeleton', 'stray', 'wither_skeleton', 'bogged', 'parched']);

/** As much of an entity as `place` looks at. */
function standIn(renderer: string, type: string, look: EntityLook, s: State, v: View): Being {
  const frozen = SHIVERING_BONES.has(type) ? s.isShaking : s.isFullyFrozen || (s.isConverting && type !== 'giant' && type !== 'zoglin') || s.isSuffocating;
  return {
    kin: type, era: 26, look, player: renderer === 'avatar', meta: { ticks_frozen: frozen ? 140 : 0, inv: s.invulnerableTicks, attach_face: s.attachFace },
    death: s.dead ? s.dead - (v.age % 1) : 0, height: s.height, scale: s.scale, size: s.size ?? 1, bed: BEDS[s.bedOrientation] * DEG, standingEyes: 0.1, upsideDown: s.isUpsideDown, wobble: s.wiggle ?? 99,
    invisible: s.isInvisible, vx: 0, vz: 0, is: (p: string) => (p === 'spin_attack' ? s.isAutoSpinAttack : p === 'swimming' ? s.isVisuallySwimming : false),
  } as unknown as Being;
}

describe.skipIf(!FILE || !DATA)('poses of the real client', () => {
  const all: Array<Line | Turned> = FILE ? fs.readFileSync(FILE, 'utf8').trim().split('\n').map((l) => JSON.parse(l)) : [];
  const lines = all.filter((l): l is Line => 'pose' in l), turns = all.filter((l): l is Turned => 'matrix' in l);
  const data: EntitiesFile = DATA ? JSON.parse(fs.readFileSync(DATA, 'utf8')) : { poses: {}, clips: {} };
  const models = new Map<string, Line[]>();
  for (const l of lines) { const k = `${l.pose} ${l.layer}`; models.set(k, [...(models.get(k) ?? []), l]); }

  it.each([...new Set(turns.map((t) => t.renderer))])('the way of %s', (renderer) => {
    const [type, look] = Object.entries(data.entities).find(([, e]) => e.renderer === renderer)!;
    const wrong: string[] = [];
    for (const { state: s, matrix: m } of turns.filter((t) => t.renderer === renderer)) {
      // what the harness's state says and no entity could: a glider's curve, a cat on a player, a stand asleep
      if ((renderer === 'avatar' && s.isFallFlying && s.shouldApplyFlyingYRot) || s.isLyingOnTopOfSleepingPlayer || s.fuseRemainingTicks > 0) continue;
      const v = view(type, s);
      v.bodyYaw = s.bodyRot * DEG; v.sleeping = s.sleeps; v.crouching = false; v.glideTicks = s.fallFlyingTimeInTicks ?? 0; v.rolling = s.rolls ?? 0;
      v.swell = s.swelling ?? 0; v.tilt = (s.xBodyRot ?? 0) * DEG; v.spinBody = (s.zBodyRot ?? 0) * DEG;
      if (type === 'fox') v.sleeping = s.sleeps;
      const got = place(mat34(), standIn(renderer, type, look, s, v), v, 0, 0, 0);
      const want = scale(translate(Float32Array.from(m), 0, -FEET, 0), 1 / 16);
      if (got.some((x, i) => Math.abs(x - want[i]) > (i % 4 === 3 ? 0.01 : 0.0006))) wrong.push(`${[...got].map((x) => x.toFixed(3))} for ${[...want].map((x) => x.toFixed(3))}  in ${JSON.stringify(s)}`);
    }
    if (wrong.length) throw new Error(`${wrong.length} wrong\n${wrong.slice(0, 3).join('\n')}`);
  });

  it.each([...models])('%s', (_, states) => {
    const { pose, rest } = states[0], parts: Part[] = rest!.map(([name, parent, x, y, z, rx, ry, rz, sx, sy, sz]) => ({ name, ...(parent >= 0 ? { parent } : {}), at: [x, y, z], rot: [rx, ry, rz], scale: [sx, sy, sz] }));
    const rig = new Rig({ size: [64, 64], parts }), name = poseName(pose, data.poses);
    const move = (name ? POSES[name] : unknown)(rig, (field) => {
      for (let n: string | undefined = pose; n; n = data.poses[n]?.base) { const c = data.clips[data.poses[n]?.clips?.[field] ?? '']; if (c) return player(c, rig); }
      return NOTHING;
    });
    const wrong = new Map<string, string>();
    for (const { state, out } of states) {
      // legs of a fox stuck in the snow go on from picture to picture there
      if (state.isFaceplanted || state.isLandingOrTakingOff) continue;
      rig.reset();
      move(view(pose, state));
      out.forEach((o, i) => {
        const j = rig.joints[i], bad: string[] = [];
        // a part that does not show may be anywhere
        for (let p = i; p >= 0; p = rig.joints[p].parent) if (!out[p][9]) { if (p === i && j.visible) bad.push('shows'); if (!bad.length) return; }
        if (o[9] && !j.visible) bad.push('hidden');
        if (!!o[10] !== j.bare) bad.push('bare');
        [j.x, j.y, j.z].forEach((v, k) => { if (Math.abs(v - o[k]) > 0.03) bad.push(`${'xyz'[k]} ${v.toFixed(3)} for ${o[k].toFixed(3)}`); });
        [j.sx, j.sy, j.sz].forEach((v, k) => { if (Math.abs(v - o[6 + k]) > 0.001) bad.push(`scale ${v.toFixed(3)} for ${o[6 + k].toFixed(3)}`); });
        const a = matrix(j.rx, j.ry, j.rz), b = matrix(o[3], o[4], o[5]);
        if (a.some((v, k) => Math.abs(v - b[k]) > 0.004)) bad.push(`turned ${[j.rx, j.ry, j.rz].map((v) => v.toFixed(3))} for ${[o[3], o[4], o[5]].map((v) => v.toFixed(3))}`);
        if (bad.length && !wrong.has(j.name)) wrong.set(j.name, `${bad.join(', ')}  in ${JSON.stringify(state).slice(0, 900)}`);
      });
    }
    expect(states.length).toBeGreaterThan(0);
    if (wrong.size) throw new Error([...wrong].map(([part, what]) => `${part}: ${what}`).join('\n'));
  });
});
