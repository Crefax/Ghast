/** What a stack in the hand does to the arm that holds it: how it is used, how it strikes, and the pose of every kind of holder. */
import type { Item } from '../../shared/protocol2.js';
import type { Being } from './being.js';
import type { ArmPose, View } from './view.js';

export const plain = (id: string | undefined): string => (id === undefined ? '' : id.startsWith('minecraft:') ? id.slice(10) : id);

/** Ticks of a stab, by the spear's material. */
const STAB: Record<string, number> = { wooden: 13, stone: 15, copper: 17, golden: 19, iron: 19, diamond: 21, netherite: 23 };
const SPEAR = /^(\w+)_spear$/;

export function swingOf(item: Item | undefined, era: number): { ticks: number; stab: boolean } {
  const spear = era >= 26 ? SPEAR.exec(plain(item?.id)) : null;
  return spear ? { ticks: STAB[spear[1]] ?? 19, stab: true } : { ticks: 6, stab: false };
}

export type UseKind = 'none' | 'eat' | 'drink' | 'block' | 'bow' | 'trident' | 'crossbow' | 'spyglass' | 'horn' | 'brush' | 'spear' | 'bundle';

/** What using an item looks like, by its id. Anything else that is used is eaten. */
export function useKind(id: string | undefined): UseKind {
  if (!id) return 'none';
  let k = KINDS.get(id);
  if (!k) KINDS.set(id, k = kindOf(plain(id)));
  return k;
}
const KINDS = new Map<string, UseKind>();
function kindOf(n: string): UseKind {
  if (n === 'shield' || n.endsWith('_sword')) return 'block';
  if (n === 'bow' || n === 'trident' || n === 'crossbow' || n === 'spyglass' || n === 'brush') return n;
  if (n === 'goat_horn') return 'horn';
  if (SPEAR.test(n)) return 'spear';
  if (n === 'potion' || n === 'milk_bucket' || n === 'honey_bottle' || n === 'ominous_bottle') return 'drink';
  if (n.endsWith('bundle')) return 'bundle';
  return 'eat';
}

const POSE: Partial<Record<UseKind, ArmPose>> = { block: 'block', bow: 'bow', trident: 'trident', crossbow: 'crossbow_charge', spyglass: 'spyglass', horn: 'horn', brush: 'brush', spear: 'spear' };
const TWO_HANDED = new Set<ArmPose>(['bow', 'crossbow_charge', 'crossbow_hold']);

function playersArm(item: Item | undefined, used: boolean, striking: boolean): ArmPose {
  if (!item) return 'empty';
  const kind = useKind(item.id);
  if (kind === 'crossbow' && item.charged && !striking) return 'crossbow_hold';
  if (used) { const p = POSE[kind]; if (p) return p; }
  return kind === 'spear' ? 'spear' : 'item';
}

const SKELETONS = new Set(['skeleton', 'stray', 'wither_skeleton', 'bogged', 'parched']);
const MELEE = /_(sword|axe|spear)$/;

/** `offHand`: the item in use is the other hand's. */
export function armPoses(b: Being, v: View, offHand: boolean): void {
  const { main, off } = b.gear, { kin: type, meta } = b;
  let first: ArmPose = 'empty', second: ArmPose = 'empty';
  v.body = 'none';
  if (b.player) {
    first = playersArm(main, v.using && !offHand, v.swing > 0);
    second = playersArm(off, v.using && offHand, v.swing > 0);
    if (TWO_HANDED.has(first)) second = off ? 'item' : 'empty';
  } else {
    // a mob's arms hang, whatever it holds, but for a spear
    if (useKind(main?.id) === 'spear' || (v.stab && v.swing > 0)) first = 'spear';
    if (useKind(off?.id) === 'spear') second = 'spear';
    const holds = plain(main?.id);
    if (SKELETONS.has(type)) {
      v.archer = holds === 'bow';
      if (holds === 'bow' && v.aggressive) first = 'bow';
      if (b.era < 9 && b.facts.variant === 'wither') first = 'bow';
    } else if (type === 'drowned') { if (holds === 'trident' && v.aggressive) first = 'trident'; }
    else if (type === 'piglin' || type === 'piglin_brute') {
      if (meta.is_dancing) v.body = 'dancing';
      else if (GOLD.test(plain(off?.id))) v.body = 'admiring';
      else if (v.aggressive && MELEE.test(holds)) v.body = 'attacking';
      else if (meta.is_charging_crossbow) v.body = 'crossbow_charge';
      else if (holds === 'crossbow' && main?.charged) v.body = 'crossbow_hold';
    } else if (type === 'pillager') {
      v.body = meta.is_charging_crossbow ? 'crossbow_charge' : holds === 'crossbow' ? 'crossbow_hold' : v.aggressive ? 'attacking' : 'none';
    } else if (type === 'vindicator' || type === 'evoker' || type === 'illusioner') {
      const casts = Number(meta.spell_casting ?? 0) !== 0;
      v.hat = type === 'illusioner';
      v.body = casts ? 'spell' : meta.is_celebrating ? 'celebrating' : !v.aggressive ? 'crossed' : type === 'vindicator' ? 'attacking' : v.hat ? 'bow' : 'crossed';
    }
    // a crossbow being drawn has no use of its own on the wire of every version
    if (v.body === 'crossbow_charge' && !v.using) v.useTicks = 0;
  }
  if (v.leftHanded) { v.left = first; v.right = second; } else { v.right = first; v.left = second; }
}
/** What a piglin looks at in its hand. */
const GOLD = /^(gold_|golden_|raw_gold|nether_gold|deepslate_gold|gilded_|light_weighted|bell$|clock$|glistering)/;
