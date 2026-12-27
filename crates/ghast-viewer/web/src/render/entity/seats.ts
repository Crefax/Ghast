/** Where a rider sits on its mount: the server moves only the mount, the client sets the others on it. */
import type { Being } from './being.js';
import { rotateAbout } from './lag.js';

type Seat = number | readonly [side: number, up: number, forth: number];

/** From 1.20.2 on: up from the feet, or also to the side and forth, blocks. Else a mount's height. */
const SEATS: Record<string, Seat | readonly Seat[]> = {
  cat: 0.5125, chicken: [0, 0.7, -0.1], cow: 1.36875, donkey: 1.1125, drowned: 2.0125, elder_guardian: 2.350625, enderman: 2.80625, endermite: 0.2375, ender_dragon: 3, evoker: 2,
  fox: [0, 0.6375, -0.25], frog: [0, 0.375, -0.25], ghast: 4.0625, happy_ghast: [[0, 4, 1.7], [-1.7, 4, 0], [0, 4, -1.7], [1.7, 4, 0]], goat: 1.1125, guardian: 0.975, hoglin: 1.49375, horse: 1.44375,
  husk: 2.075, illusioner: 2, llama: [0, 1.37, -0.3], trader_llama: [0, 1.37, -0.3], mooshroom: 1.36875, mule: 1.2125, nautilus: 1.1375, ocelot: 0.6375, parrot: 0.4625, phantom: 0.3375, pig: 0.86875,
  piglin: 2.0125, piglin_brute: 2.0125, pillager: 2, ravager: [0, 2.2625, -0.0625], sheep: 1.2375, silverfish: 0.2375, skeleton_horse: 1.31875, sniffer: 2.09375, spider: 0.765, turtle: [0, 0.55625, -0.25],
  vex: 0.7375, vindicator: 2, warden: 3.15, witch: 2.2625, wolf: [0, 0.81875, -0.0625], zoglin: 1.49375, zombie: 2.0125, zombie_horse: 1.31875, zombie_nautilus: 1.1375, zombie_villager: 2.125, zombified_piglin: 2,
};
/** How much higher a rider's feet are than the seat. */
const LEGS: Record<string, number> = {
  allay: 0.04, vex: 0.04, evoker: -0.6, illusioner: -0.6, pillager: -0.6, vindicator: -0.6, ghast: 0.5, happy_ghast: 0.5, giant: -3.75, phantom: -0.125, wither_skeleton: -0.875,
};
/** The animals that fit into a boat: they stand across it when it is full. */
const ANIMALS = /^(armadillo|axolotl|bee|cat|chicken|cow|fox|frog|goat|llama|mooshroom|ocelot|panda|parrot|pig|rabbit|sheep|strider|trader_llama|turtle|wolf)$/;
const BONES = /^(skeleton|stray|bogged|parched|zombie|husk|drowned|piglin|piglin_brute|zombie_villager|zombified_piglin)$/;

function seat(mount: Being, index: number, riders: number, animal: boolean): readonly [number, number, number] {
  const { kin, height } = mount;
  if (/boat$|raft$/.test(kin)) {
    let forth = kin.includes('chest') ? 0.15 : 0;
    if (riders > 1) forth = (index ? -0.6 : 0.2) + (animal ? 0.2 : 0);
    return [0, kin.includes('raft') ? height * 0.8888889 : height / 3, forth];
  }
  if (kin.endsWith('minecart')) return [0, 0.1875, 0];
  if (kin.startsWith('camel')) return [0, height * mount.scale - (mount.is('sitting') ? 0.9 : 0.375), (riders > 1 && index ? -0.7 : 0.5) + (riders > 1 && animal ? 0.2 : 0)];
  if (kin === 'slime' || kin === 'magma_cube') return [0, height - 0.015625 * mount.size, 0];
  const s = SEATS[kin], one = Array.isArray(s) && typeof s[0] !== 'number' ? (s as readonly Seat[])[Math.min(index, s.length - 1)] : s as Seat | undefined;
  const at = one === undefined ? [0, height, 0] as const : typeof one === 'number' ? [0, one, 0] as const : one;
  return mount.baby ? [at[0] / 2, at[1] / 2, at[2] / 2] : at;
}

/** Sets a rider on its mount. `index`: the how-many-th of its `riders`. */
export function sit(b: Being, mount: Being, index = 0, riders = 1): void {
  const animal = ANIMALS.test(b.kin), boat = mount.era > 8 && /boat$|raft$/.test(mount.kin);
  b.boat = boat ? mount : null;
  b.across = boat && animal && riders >= (mount.kin.includes('chest') ? 1 : 2) ? (b.id % 2 ? 1.5 : 0.5) * Math.PI : 0;
  if (mount.era < 20) {
    // three quarters up the mount, a boat's bottom; players sit lower
    const up = /boat$/.test(mount.kin) ? (mount.era < 9 ? -0.3 : -0.1) : mount.kin.endsWith('minecart') ? 0 : mount.kin === 'horse' && mount.era < 13 ? mount.height * 0.75 - 0.1 : mount.height * 0.75;
    b.x = mount.x; b.z = mount.z; b.y = mount.y + up - (b.player ? 0.35 : 0);
    return;
  }
  const [side, up, forth] = seat(mount, index, riders, animal);
  const [x, z] = rotateAbout(side, forth, Math.PI - mount.yaw);
  b.x = mount.x + x; b.z = mount.z + z;
  b.y = mount.y + up + (b.player ? -0.6 : LEGS[b.kin] ?? (BONES.test(b.kin) ? -0.7 : 0));
}
