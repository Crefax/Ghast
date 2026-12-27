/** What an entity does by itself from tick to tick, what is read out of its metadata, and which rule of the data it gets. */
import { describe, expect, it } from 'vitest';
import type { Rule } from '../../src/shared/entity-data.js';
import type { EntityMeta, Equipment } from '../../src/shared/protocol2.js';
import { Being } from '../../src/render/entity/being.js';
import { dyeRgb, factsOf, fishOf, rainbow, villagerOf, woolRgb } from '../../src/render/entity/facts.js';
import { kinOf } from '../../src/render/entity/habits.js';
import { Lag, wrap } from '../../src/render/entity/lag.js';
import { bodyFor, frameOf, holds, ruleFor } from '../../src/render/entity/library.js';
import { repaint } from '../../src/render/entity/trimmings.js';
import { useKind } from '../../src/render/entity/uses.js';

const being = (type: string, meta: EntityMeta = {}, gear: Equipment = {}, era = 26, kind = 3): Being => {
  const b = new Being(5, kind, type, era);
  b.meta = meta; b.gear = gear; b.facts = factsOf(b);
  return b;
};
const go = (b: Being, ticks: number, dx = 0, dy = 0, dz = 0): Being => { for (let i = 0; i < ticks; i++) { b.x += dx; b.y += dy; b.z += dz; b.tick(); } return b; };

describe('a being', () => {
  it('walks: the strength goes four tenths of the way in every tick', () => {
    const b = go(being('cow'), 1), v = go(b, 2, 0, 0, 0.1).at(1);
    // four times 0.1 block: 0.4 · 0.4 = 0.16, then 0.16 + 0.24 · 0.4 = 0.256
    expect(v.speed).toBeCloseTo(0.256, 6); expect(v.pos).toBeCloseTo(0.416, 6);
    expect(b.at(0).speed).toBeCloseTo(0.16, 6);
    b.meta = { baby: true };
    expect(b.at(1).pos).toBeCloseTo(1.248, 6); expect(b.view.ageScale).toBe(0.5);
  });

  it('the body of a mob lies as it goes, and follows a head that stays turned', () => {
    const b = being('zombie');
    b.yaw = b.headYaw = Math.PI; go(b, 1);
    expect(b.at(1).bodyYaw).toBeCloseTo(0, 6);
    b.headYaw = Math.PI - 1.5; go(b, 1); // 86°: the body is taken along to 75°
    expect(wrap(b.at(1).bodyYaw)).toBeCloseTo(1.5 - 75 * Math.PI / 180, 5);
    go(b, 25);
    expect(b.at(1).headY).toBeCloseTo(0, 5);
  });

  it('a player that goes backwards still faces forward, from 1.9 on', () => {
    // before, the body turns after the way as far as the head lets it, 75°, and a fifth of that back
    for (const [era, body] of [[26, 0], [8, Math.PI / 3]] as const) {
      const b = being('player', {}, {}, era, 1);
      b.yaw = b.headYaw = Math.PI; // south, +z
      go(b, 60, 0, 0, -0.2);
      expect(Math.abs(wrap(b.at(1).bodyYaw))).toBeCloseTo(body, 4);
    }
  });

  it('strikes for six ticks and rides without walking', () => {
    const b = go(being('player', {}, {}, 26, 1), 1);
    b.strike();
    const seen = Array.from({ length: 8 }, () => { b.tick(); return b.at(0.5).swing; });
    expect(seen.map((s) => Math.round(s * 12) / 12)).toEqual([0, 1 / 12, 3 / 12, 5 / 12, 7 / 12, 9 / 12, 11 / 12, 0].map((s) => Math.round(s * 12) / 12));
    b.mount = being('boat'); go(b, 5, 0.3);
    expect(b.at(1).speed).toBe(0); expect(b.view.riding).toBe(true);
  });

  it('knows its arms by what it holds and does', () => {
    const p = go(being('player', {}, { main: { id: 'minecraft:bow' }, off: { id: 'minecraft:torch' } }, 26, 1), 1);
    expect([p.at(0).right, p.view.left]).toEqual(['item', 'item']);
    p.flags = 16; p.tick();
    expect([p.at(0.5).right, p.view.left, p.view.useTicks]).toEqual(['bow', 'item', 1.5]);
    p.meta = { player_main_hand: 0 };
    expect([p.at(0).right, p.view.left]).toEqual(['item', 'bow']);
    const s = being('skeleton', { mob_flags: 4 }, { main: { id: 'minecraft:bow' } });
    expect(s.at(0).right).toBe('bow');
    expect(being('vindicator', {}).at(0).body).toBe('crossed'); expect(being('vindicator', { mob_flags: 4 }).at(0).body).toBe('attacking');
    expect(useKind('minecraft:golden_carrot')).toBe('eat'); expect(useKind('minecraft:diamond_sword')).toBe('block');
  });

  it('has the habits of its kind', () => {
    const sheep = go(being('sheep'), 1);
    sheep.event(10); go(sheep, 10);
    expect(sheep.at(0).eatDown).toBe(1); expect(sheep.view.eatAngle).toBeGreaterThan(0.4);
    const horse = go(being('horse', { flags: 32 }), 1);
    expect([horse.at(1).rear, horse.view.longEars]).toEqual([expect.closeTo(0.45, 6), false]);
    // 1.8.9 has one entity for all of them; the server gives the rest the names of later versions
    const donkey = go(being('EntityHorse', { horse_type: 1, flags: 32, saddled: true, chest: true }, {}, 8), 1), { rear, chest, saddled, longEars } = donkey.at(1);
    expect([rear, chest, saddled, longEars]).toEqual([expect.closeTo(0.45, 6), true, true, true]);
    const lid = go(being('shulker', { peek: 100 }), 4);
    expect(lid.at(1).peek).toBeCloseTo(0.2, 6);
    const creeper = go(being('creeper', { swell_dir: 1 }), 14);
    expect(creeper.at(1).swell).toBeCloseTo(0.5, 6);
    const golem = go(being('iron_golem'), 1);
    golem.event(4); go(golem, 3);
    expect(golem.at(0.5).attack).toBeCloseTo(6.5, 6);
  });

  it('a slime is long in the air and flat when it lands', () => {
    const b = go(being('slime', { size: 2 }), 5);
    go(b, 2, 0, 0.3); expect(b.at(1).squish).toBeGreaterThan(0.2);
    go(b, 3); expect(b.at(1).squish).toBeLessThan(0.1); expect(b.size).toBe(2);
  });

  it('goes by the names of 26.x', () => {
    expect([kinOf('PigZombie'), kinOf('Cow'), kinOf('villager_golem'), kinOf('allay')]).toEqual(['zombified_piglin', 'cow', 'iron_golem', 'allay']);
  });
});

describe('facts', () => {
  it('reads variants by name or number', () => {
    expect(being('cow', { variant: 'minecraft:warm' }).facts.variant).toBe('warm');
    expect(being('horse', { type_variant: 3 | 2 << 8 }).facts).toMatchObject({ variant: 'brown', markings: 'white_field' });
    expect(being('rabbit', { type: 99 }).facts.variant).toBe('evil');
    expect(being('EntityHorse', { horse_type: 1 }, {}, 8).facts.type).toBe('donkey');
    expect(being('panda', { main_gene: 4, hidden_gene: 1 }).facts.variant).toBe('normal');
    expect(being('armor_stand', { client_flags: 1 }).facts).toMatchObject({ small: true, baby: true });
    expect(being('iron_golem', { health: 40 }).facts.crackiness).toBe('medium');
    expect(being('wither', { inv: 220 }).facts).toMatchObject({ invulnerable: true, armored: false });
  });

  it('reads villagers and fish', () => {
    expect(villagerOf(being('villager', { villager_data: { type: 'minecraft:snow', profession: 'minecraft:mason', level: 4 } }))).toEqual({ type: 'snow', profession: 'mason', level: 4 });
    expect(being('villager').facts).toMatchObject({ type: 'plains', profession: 'none', level: '1' });
    expect(fishOf(being('tropical_fish', { type_variant: 14 << 24 | 1 << 16 | 2 << 8 | 1 }))).toEqual({ large: true, pattern: 'glitter', body: 'orange', second: 'red' });
  });

  it('has the colours of dyes and wool', () => {
    expect(dyeRgb('minecraft:red')).toBe(0xb02e26); expect(dyeRgb(14, 8)).toBe(0x993333);
    expect(woolRgb(0, 26)).toBe(0xe6e6e6); expect(woolRgb(14, 26)).toBe(0x84221c);
    const b = being('sheep'); // number 5: at age 0 lime, 25 ticks on pink
    expect(rainbow(b, 0)).toBe(woolRgb(5, 26)); expect(rainbow(b, 25)).toBe(woolRgb(6, 26));
  });
});

describe('the rules of the data', () => {
  const rules: Rule[] = [{ when: { baby: true, variant: 'warm' }, tex: 1, model: 'warm_baby' }, { when: { variant: 'warm' }, tex: 2 }, { tex: 3 }];
  it('the first that holds counts', () => {
    expect(holds({ baby: true }, { baby: false })).toBe(false); expect(holds(undefined, {})).toBe(true);
    expect(ruleFor(rules, { baby: true, variant: 'warm' })?.tex).toBe(1); expect(ruleFor(rules, { variant: 'warm' })?.tex).toBe(2); expect(ruleFor(rules, { variant: 'cold' })?.tex).toBe(3);
  });
  it('the body is the one the rule names, else by age', () => {
    const models = { adult: { tree: 1, pose: 'cow' }, baby: { tree: 2, pose: 'cow' }, warm_baby: { tree: 3, pose: 'cow' } };
    expect(bodyFor(models, rules[0], true)?.tree).toBe(3); expect(bodyFor(models, rules[1], true)?.tree).toBe(2); expect(bodyFor(models, undefined, false)?.tree).toBe(1);
    expect(bodyFor({ small: { tree: 9, pose: 'fish' } }, undefined, false)?.tree).toBe(9);
  });
  it('animated textures go by ticks', () => { expect([0, 1, 2, 4, 5].map((t) => frameOf([[7, 2], [3, 3]], t))).toEqual([7, 7, 3, 3, 7]); });
  it('a trim has the shades of its material', () => {
    const px = new Uint8ClampedArray([224, 224, 224, 255, 0, 0, 0, 0, 9, 9, 9, 255]);
    repaint(px, [0xe0e0e0, 0], [0x102030, 0xffffff]);
    expect([...px]).toEqual([16, 32, 48, 255, 0, 0, 0, 0, 9, 9, 9, 255]);
  });
});

describe('Lag', () => {
  it('is between two ticks, angles the short way', () => {
    const l = new Lag(1); l.to(3); expect(l.at(0.25)).toBe(1.5);
    const a = new Lag(3); a.to(-3); expect(a.turn(0.5)).toBeCloseTo(Math.PI, 6);
    l.set(0); l.step(true, 0.4, 0.1); l.step(true, 0.4, 0.1); l.step(true, 0.4, 0.1); expect(l.now).toBe(1);
  });
});
