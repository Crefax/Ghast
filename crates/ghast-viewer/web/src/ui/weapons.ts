/** How long an attack takes to recover with an item in the hand (from 1.9 on). The wire does not say it: these are the game's own values. */
import type { Item } from '../shared/protocol2.js';
import { bare } from './components.js';

/** Attacks per second by the end of the item's name; the first that fits. */
const SPEEDS: ReadonlyArray<readonly [RegExp, number]> = [
  [/_sword$/, 1.6], [/^(wooden|stone)_axe$/, 0.8], [/^iron_axe$/, 0.9], [/_axe$/, 1], [/_pickaxe$/, 1.2], [/_shovel$/, 1],
  [/^(wooden|golden)_hoe$/, 1], [/^(stone|copper)_hoe$/, 2], [/^iron_hoe$/, 3], [/^trident$/, 1.1], [/^mace$/, 0.6],
];
/** Without a weapon. */
const HAND = 4;

/** Ticks until the attack is at full strength again. */
export function attackTicks(held: Item | null, version: number): number {
  if (version < 9) return 1;
  const id = held ? bare(held.id) : '';
  return 20 / (SPEEDS.find(([re]) => re.test(id))?.[1] ?? HAND);
}
