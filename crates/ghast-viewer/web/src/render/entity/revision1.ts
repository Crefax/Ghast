/**
 * What wire revision 1 says of entities, in the words of revision 2: its names and numbers are 1.8's, whatever the bot
 * played. Old recordings have nothing else.
 */
import { LOOK, NO_COLOR, S, readJson, readLooks, type Reader } from '../../shared/protocol.js';
import type { EntityMeta, Equipment, Item } from '../../shared/protocol2.js';
import type { EntityText } from '../../ui/itemtext.js';
import { SELF } from '../../shared/protocol.js';
import type { Crowd } from './crowd.js';

/** `variant` of SPAWN (protocol.ts mobVariant) as metadata. */
export function metaOf(name: string, v: number): Partial<EntityMeta> {
  switch (name) {
    case 'Slime': case 'LavaSlime': return { size: v };
    case 'Villager': return { profession: v };
    case 'Sheep': return { wool: v };
    case 'EntityHorse': return { horse_type: v >> 8, type_variant: v & 255 };
    case 'Skeleton': return { skeleton_type: v };
    case 'Zombie': return { zombie_villager: v !== 0 };
    case 'Wolf': return { flags: v & 7, angry: (v & 2) !== 0, collar_color: 15 - (v >> 4) };
    case 'Ozelot': return { cat_type: v };
    case 'Rabbit': return { type: v };
    case 'Bat': return { flags: v };
    case 'Ghast': return { is_charging: v === 1 };
    case 'Guardian': return { elder: v !== 0 };
    case 'ArmorStand': return { client_flags: v };
    default: return name.startsWith('Minecart') && v ? { custom_display_block: v } : {};
  }
}

/** A stack by 1.8's numbers. `#267`: the item model files know the numbers. */
export const itemOf = (id: number, meta: number, rgb?: number): Item | undefined =>
  (id ? { id: ARMOUR[id] ?? `#${id}`, ...(meta ? { damage: meta } : {}), ...(rgb !== undefined && rgb !== NO_COLOR ? { dye: rgb } : {}) } : undefined);

/** 298 to 317: armour, the only things whose looks go by the name. */
const ARMOUR: Record<number, string> = {};
['leather', 'chainmail', 'iron', 'diamond', 'golden'].forEach((m, i) => ['helmet', 'chestplate', 'leggings', 'boots'].forEach((p, k) => { ARMOUR[298 + i * 4 + k] = `minecraft:${m}_${p}`; }));
const SLOTS = ['', 'feet', 'legs', 'chest', 'head'] as const;
/** The poses of an armour stand, in the order LOOKS has them. */
const STAND = ['head_pose', 'body_pose', 'left_arm_pose', 'right_arm_pose', 'left_leg_pose', 'right_leg_pose'];

export function readOld(crowd: Crowd, type: number, r: Reader, t: number): void {
  switch (type) {
    case S.SPAWN: {
      const id = r.u32(), kind = r.u8(), name = r.str(), label = r.str();
      const s = { id, kind, type: name, uuid: '', x: r.f64(), y: r.f64(), z: r.f64(), yaw: r.f32(), pitch: r.f32(), headYaw: r.f32(), width: r.f32(), height: r.f32(), data: 0 };
      const item = r.u16(), damage = r.u16(), variant = r.pos + 2 <= r.end ? r.u16() : 0;
      // of an orb the value, of falling blocks the state
      s.data = kind === 5 ? damage : item << 4 | damage & 15;
      const b = crowd.spawn(s, t), held = itemOf(item, damage);
      if (held && kind !== 5) { if (kind === 1 || kind === 3) b.gear = { main: held }; else b.meta.item = held; }
      crowd.patch(id, { ...metaOf(name, variant), ...(label ? { name: label } : {}) });
      break;
    }
    case S.EQUIP: {
      const b = crowd.being(r.u32()), item = itemOf(r.u16(), r.u16());
      if (!b) break;
      if (b.alive || b.kin === 'armor_stand') { b.gear = { ...b.gear, main: item }; crowd.dress(b); } else b.meta.item = item;
      break;
    }
    case S.LOOKS: {
      const l = readLooks(r), b = crowd.being(l.id);
      if (!b) break;
      const gear: Equipment = { ...(b.gear.main ? { main: b.gear.main } : {}) };
      for (const [slot, item, meta, rgb] of l.armour) { const at = SLOTS[slot]; if (at) gear[at] = itemOf(item, meta, rgb); }
      b.gear = gear;
      const patch: Partial<EntityMeta> = {};
      if (l.id !== SELF && b.kin !== 'armor_stand') patch.baby = (l.flags & LOOK.BABY) !== 0;
      if (l.pose) STAND.forEach((k, i) => { patch[k] = l.pose!.slice(i * 3, i * 3 + 3); });
      crowd.patch(l.id, patch);
      break;
    }
    // the real kind of an entity that revision 1 draws as another
    case S.ENTITY: {
      const e = readJson<EntityText>(r), m = crowd.members.get(e.id);
      if (!m) break;
      const { being: old } = m, { kind, width, height, data, uuid, x, y, z, yaw, pitch, headYaw } = old;
      const b = crowd.spawn({ id: e.id, kind, type: e.type, uuid, x, y, z, yaw, pitch, headYaw, width, height, data }, t);
      b.gear = old.gear; b.meta = old.meta; b.flags = old.flags;
      if (e.item) b.meta.item = { id: e.item.id, count: e.item.count };
      crowd.members.get(e.id)!.vehicle = m.vehicle;
      crowd.dress(b);
      break;
    }
  }
}
