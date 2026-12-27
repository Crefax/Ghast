/** The entities of a session from the server's messages: who is there, where at a moment, what they wear, who rides whom. */
import { describe, expect, it } from 'vitest';
import { S, SELF, Writer, writeLooks } from '../../src/shared/protocol.js';
import { Reader } from '../../src/shared/protocol.js';
import { S2 } from '../../src/shared/protocol2.js';
import type { EntitiesFile } from '../../src/shared/entity-data.js';
import type { Library } from '../../src/render/entity/library.js';
import type { Sheets } from '../../src/render/entity/sheets.js';
import { Skins } from '../../src/render/entity/skinsheet.js';
import type { PoseSample } from '../../src/track.js';
import { Crowd, type Ask } from '../../src/render/entity/crowd.js';
import { metaOf } from '../../src/render/entity/revision1.js';
import { sit } from '../../src/render/entity/seats.js';
import { Being } from '../../src/render/entity/being.js';
import type { BlockFacts } from '../../src/render/entity/blockfacts.js';

const BOT: PoseSample = { t: 0, x: 0, y: 64, z: 0, yaw: 0, pitch: 0, headYaw: 0, flags: 0 };
/** The payload of one message. */
function say(c: Crowd, type: number, write: (w: Writer) => void, t = 0): void {
  const w = new Writer();
  write(w);
  c.handle(type, new Reader(w.done()), t);
}
const spawnOld = (c: Crowd, id: number, name: string, kind = 3, item = 0, meta = 0, variant = 0): void => say(c, S.SPAWN, (w) => {
  w.u32(id).u8(kind).str(name).str('').f64(1).f64(64).f64(2).f32(0).f32(0).f32(0).f32(0.6).f32(1.8).u16(item).u16(meta).u16(variant);
});
const spawn = (c: Crowd, id: number, type: string, x = 1, z = 2, kind = 3): Being =>
  c.spawn({ id, kind, type, uuid: '', x, y: 64, z, yaw: Math.PI, pitch: 0, headYaw: Math.PI, width: 1.4, height: 1.6, data: 0 }, 0);

describe('the crowd', () => {
  it('follows moves a tenth of a second behind, tick by tick', () => {
    const c = new Crowd();
    c.use(26, null);
    const cow = spawn(c, 7, 'minecraft:cow');
    expect(cow.type).toBe('cow');
    say(c, S.MOVES, (w) => { w.u16(1).u32(7).f64(2).f64(64).f64(2).f32(0).f32(0).f32(0); }, 100);
    c.step(100, 0, 10, BOT); expect(cow.x).toBe(1);
    c.step(150, 16, 11, BOT); expect(cow.x).toBeCloseTo(1.5, 5); expect(cow.ticks).toBe(2);
    // away for a minute: not all ticks are made up for
    c.step(200, 32, 1200, BOT); expect(cow.ticks).toBe(12);
  });

  it('keeps what changed of the metadata, null goes back', () => {
    const c = new Crowd();
    c.use(26, null);
    spawn(c, 7, 'minecraft:cow');
    c.patch(7, { baby: true, variant: 'minecraft:cold' });
    expect(c.being(7)!.facts).toMatchObject({ baby: true, variant: 'cold' });
    c.patch(7, { baby: null as unknown as boolean });
    expect(c.being(7)!.facts.baby).toBe(false); expect(c.being(7)!.meta.variant).toBe('minecraft:cold');
  });

  it('a dead one lies down before it goes', () => {
    const c = new Crowd(), b = spawn(c, 7, 'minecraft:cow');
    say(c, S.EVENTS, (w) => { w.u16(2).u32(7).u8(1).u32(7).u8(2); });
    say(c, S.REMOVE, (w) => { w.u16(1).u32(7); });
    c.step(0, 0, 1, BOT); expect(b.hurt).toBe(9); expect(c.members.size).toBe(1);
    for (let i = 2; i < 25; i++) c.step(0, 0, i, BOT);
    expect(c.members.size).toBe(0);
  });

  it('while nobody looks the dead are gone at once, and nothing that is only seen waits for the next picture', () => {
    const onlooker = { away: false }, c = new Crowd(null, onlooker), events = (...list: Array<[number, number]>): void => say(c, S.EVENTS, (w) => { w.u16(list.length); for (const [id, ev] of list) w.u32(id).u8(ev); });
    c.step(0, 0, 1, BOT);
    onlooker.away = true;
    for (let id = 100; id < 200; id++) { spawn(c, id, 'minecraft:cow'); events([id, 1], [id, 2]); say(c, S.REMOVE, (w) => { w.u16(1).u32(id); }); }
    expect(c.members.size).toBe(0);
    spawn(c, 7, 'minecraft:item', 1, 2, 2);
    say(c, S.COLLECT, (w) => { w.u32(7).u32(SELF); });
    expect([c.members.size, c.pickups.length]).toEqual([0, 0]);
    const cow = spawn(c, 8, 'minecraft:cow');
    events([8, 1]); expect(cow.hurt).toBe(0);
    say(c, S2.EQUIP2, (w) => { w.u32(8).bytes(new TextEncoder().encode('{"head":{"id":"minecraft:iron_helmet"}}')); });
    events([8, 2]); expect([cow.gear.head?.id, cow.death]).toEqual(['minecraft:iron_helmet', 1]); // that is how it is
    onlooker.away = false;
    say(c, S.REMOVE, (w) => { w.u16(1).u32(8); });
    expect(c.members.size).toBe(1);
  });

  it('in a recording that stands still they are where a seek says, with no way to there', () => {
    const c = new Crowd(), cow = spawn(c, 7, 'minecraft:cow'), w = new Writer();
    c.step(1000, 0, 10, BOT);
    w.u16(1).u32(7).f64(3).f64(64).f64(2).f32(0).f32(0).f32(0);
    c.handle(S.MOVES, new Reader(w.done()), 1000, true);
    c.step(1000, 16, 10, BOT);
    expect(cow.x).toBe(3);
  });

  it('the bot lies until it is said to live again, or another world comes; what it wears and whether it burns stays', () => {
    for (const again of [(c: Crowd) => c.revive(), (c: Crowd) => c.clear()]) {
      const c = new Crowd(), burning = 1;
      say(c, S2.EQUIP2, (w) => { w.u32(SELF).bytes(new TextEncoder().encode('{"head":{"id":"minecraft:iron_helmet"}}')); });
      say(c, S.ESTATE, (w) => { w.u16(1).u32(SELF).u8(burning).u32(0); });
      say(c, S.EVENTS, (w) => { w.u16(2).u32(SELF).u8(1).u32(SELF).u8(2); });
      for (let i = 1; i < 40; i++) c.step(0, 0, i, BOT);
      expect([c.self.death, c.self.hurt]).toEqual([20, 0]); // (the red of the hit goes by itself)
      again(c);
      c.step(0, 0, 41, BOT);
      expect([c.self.death, c.self.burning, c.self.gear.head?.id]).toEqual([0, true, 'minecraft:iron_helmet']);
    }
  });

  it('events: blows with either hand, and the game\'s own', () => {
    const c = new Crowd(), b = spawn(c, 7, 'minecraft:sheep');
    say(c, S.EVENTS, (w) => { w.u16(2).u32(7).u8(3).u32(7).u8(128 + 10); });
    c.step(0, 0, 1, BOT); c.step(0, 0, 2, BOT);
    const v = b.at(0.5);
    expect(v.swing).toBeGreaterThan(0); expect(v.swingLeft).toBe(true); expect(v.eatDown).toBeGreaterThan(0);
  });

  it('a picked up item flies', () => {
    const c = new Crowd();
    spawn(c, 7, 'minecraft:item', 1, 2, 2);
    c.step(0, 0, 5, BOT);
    say(c, S.COLLECT, (w) => { w.u32(7).u32(SELF); });
    expect(c.members.size).toBe(0); expect(c.pickups).toMatchObject([{ from: [1, 64, 2], to: SELF, at: 5 }]);
  });

  it('riders sit on their mount, and so do theirs', () => {
    const c = new Crowd();
    c.use(26, null);
    const horse = spawn(c, 1, 'minecraft:horse', 10, 10), man = spawn(c, 2, 'minecraft:player', 0, 0, 1), bird = spawn(c, 3, 'minecraft:parrot', 0, 0);
    say(c, S.ESTATE, (w) => { w.u16(2).u32(2).u8(0).u32(2).u32(3).u8(0).u32(3); });
    c.step(0, 0, 1, BOT);
    expect([man.x, man.z]).toEqual([10, 10]); expect(man.y).toBeCloseTo(64 + 1.44375 - 0.6, 5);
    expect(bird.y).toBeCloseTo(man.y + 1.6, 5);
    expect([horse.ridden, man.ridden, bird.ridden]).toEqual([true, true, false]); expect(man.at(0).riding).toBe(true);
  });

  it('what came before the version is known counts after it', () => {
    const c = new Crowd(), json = (type: number, id: number, v: unknown): void => say(c, type, (w) => { w.u32(id); for (const x of new TextEncoder().encode(JSON.stringify(v))) w.u8(x); });
    const gear = { main: { id: 'minecraft:iron_sword' }, off: { id: 'minecraft:shield' }, chest: { id: 'minecraft:elytra' } };
    json(S2.META, SELF, { name: 'Bot', pose: 'fall_flying' }); json(S2.EQUIP2, SELF, gear);
    say(c, S.SKIN, (w) => { w.u32(SELF).u8(1).str('skins/ab.png').str(''); });
    const boat = spawn(c, 1, 'minecraft:oak_boat', 10, 10); spawn(c, 2, 'minecraft:villager', 10, 10); spawn(c, 3, 'minecraft:pig', 10, 10);
    boat.height = 0.5625; json(S2.META, 3, { seat: 1 }); json(S2.EQUIP2, 2, { main: { id: 'minecraft:emerald' } });
    say(c, S.ESTATE, (w) => { w.u16(3).u32(SELF).u8(128 | 8).u32(0).u32(2).u8(1).u32(2).u32(3).u8(0).u32(2); });
    say(c, S.EVENTS, (w) => { w.u16(1).u32(3).u8(2); });
    c.use(26, null);
    expect(c.self).toMatchObject({ era: 26, gear, meta: { name: 'Bot', pose: 'fall_flying' }, flags: 128 | 8, skin: 'skins/ab.png', slim: true });
    expect(c.self.is('fall_flying')).toBe(true);
    expect(c.being(2)).toMatchObject({ era: 26, type: 'villager', gear: { main: { id: 'minecraft:emerald' } }, flags: 1, x: 10, z: 10 }); expect(c.being(3)!.death).toBe(1);
    // the seats are those of the version too: before 1.9 a boat has only one
    c.step(0, 0, 1, BOT);
    expect(c.being(2)!.z).toBeCloseTo(10.2, 5); expect(c.being(3)!.z).toBeCloseTo(9.6, 5);
  });

  it('players without a skin of their own have the one of their UUID, with its arms', () => {
    const file = (...names: string[]): EntitiesFile => ({ textures: names.map((name) => ({ name })), entities: { player: { models: {} }, player_slim: { models: {} } } }) as unknown as EntitiesFile;
    const c = new Crowd(), id = (last: string): string => `00000000-0000-0000-0000-00000000000${last}`, player = (n: number, last: string): Being => c.spawn({ id: n, kind: 1, type: 'player', uuid: id(last), x: 0, y: 64, z: 0, yaw: 0, pitch: 0, headYaw: 0, width: 0.6, height: 1.8, data: 0 }, 0);
    const a = player(1, '1'), b = player(2, '9'), own = player(3, '1');
    say(c, S.SKIN, (w) => { w.u32(3).u8(0).str('skins/ab.png').str(''); });
    c.use(8, file('entity/steve', 'entity/alex'));
    expect([a.standard, a.slim, a.look === c.actor('player_slim').look]).toEqual(['entity/alex', true, true]); expect([own.standard, own.slim]).toEqual([undefined, false]);
    c.use(26, file('entity/player/wide/steve'));
    const looks = (n: number): unknown[] => { const x = c.being(n)!; return [x.standard, x.slim]; };
    expect([looks(1), looks(2), looks(3)]).toEqual([['entity/player/slim/ari', true], ['entity/player/wide/alex', false], [undefined, false]]); expect(b.uuid).toBe(id('9'));
    // the bot is Steve until the player list says who it is; its own skin counts as soon as it is there
    expect(looks(SELF)).toEqual(['entity/player/wide/steve', false]);
    c.identify(id('1')); expect(looks(SELF)).toEqual(['entity/player/slim/ari', true]);
    say(c, S.SKIN, (w) => { w.u32(SELF).u8(0).str('skins/cd.png').str(''); }); expect(looks(SELF)).toEqual([undefined, false]);
  });

  it('two in a boat, one behind the other', () => {
    const boat = new Being(1, 4, 'oak_boat', 26, 1.375, 0.5625), a = new Being(2, 1, 'player', 26), b = new Being(3, 1, 'player', 26);
    boat.yaw = Math.PI; // to the south, +z
    sit(a, boat, 0, 2); sit(b, boat, 1, 2);
    expect(a.z).toBeCloseTo(0.2, 5); expect(b.z).toBeCloseTo(-0.6, 5); expect(a.y).toBeCloseTo(0.1875 - 0.6, 5);
    boat.yaw = Math.PI / 2; sit(b, boat, 1, 2); // to the west, -x
    expect(b.x).toBeCloseTo(0.6, 5);
  });

  it('asks for the light where they came to, and not again', async () => {
    const seen: number[][] = [];
    const ask: Ask = (at) => { seen.push([...at]); return Promise.resolve({ light: new Uint8Array(at.length / 3).fill(0x93), states: new Uint32Array(at.length / 3).fill(9) }); };
    const c = new Crowd(ask);
    c.use(26, null, { water: (s: number) => s === 9, name: () => '' } as unknown as BlockFacts);
    const b = spawn(c, 7, 'minecraft:cow');
    c.step(0, 0, 1, BOT);
    await Promise.resolve(); await Promise.resolve(); await Promise.resolve();
    expect(seen).toEqual([[0, 65, 0, 1, 65, 2]]);
    expect([b.block, b.sky, b.inWater]).toEqual([3, 9, true]);
    for (let i = 2; i < 5; i++) { c.step(0, 0, i, BOT); await new Promise((r) => setTimeout(r)); }
    // (in turn, a tenth of those that stand still)
    expect(seen.length).toBeLessThanOrEqual(3);
  });
});

describe('skins', () => {
  it('the default of a UUID is a texture of the version, else Steve or Alex', () => {
    const names = ['entity/player/wide/steve', 'entity/player/slim/alex', 'entity/player/wide/zuri'], lib = { indexOf: (n: string) => { const i = names.indexOf(n); return i < 0 ? undefined : i; }, named: (n: string) => (names.includes(n) ? n : undefined) };
    const skins = new Skins(lib as unknown as Library, {} as Sheets);
    expect([skins.skin('', false, 'entity/player/wide/zuri'), skins.skin('', true, 'entity/player/slim/gone'), skins.skin(undefined)]).toEqual(['entity/player/wide/zuri', 'entity/player/slim/alex', 'entity/player/wide/steve']);
  });
});

describe('revision 1', () => {
  it('names variants, armour and what is held', () => {
    const c = new Crowd();
    c.use(8, null);
    spawnOld(c, 1, 'Sheep', 3, 0, 0, 14 | 16); spawnOld(c, 2, 'Zombie', 3, 267);
    expect(c.being(1)!.meta.wool).toBe(30); expect(c.being(2)!.gear.main).toEqual({ id: '#267' }); expect(c.being(2)!.kin).toBe('zombie');
    const w = new Writer();
    writeLooks(w, 2, { flags: 1, armour: [[4, 298, 0, 0x3c44aa], [1, 313, 5, 0xffffffff]] });
    c.handle(S.LOOKS, new Reader(w.done(), 5), 0); // behind its type and length
    expect(c.being(2)!.gear).toEqual({ main: { id: '#267' }, head: { id: 'minecraft:leather_helmet', dye: 0x3c44aa }, feet: { id: 'minecraft:diamond_boots', damage: 5 } });
    expect(c.being(2)!.meta.baby).toBe(true);
  });

  it('a falling block has its state, a wolf its collar', () => {
    const c = new Crowd();
    spawnOld(c, 1, 'FallingSand', 4, 12, 1);
    expect(c.being(1)!.data).toBe(12 << 4 | 1);
    expect(metaOf('Wolf', 4 | 1 << 4)).toEqual({ flags: 4, angry: false, collar_color: 14 });
  });

  it('ENTITY tells the real kind', () => {
    const c = new Crowd();
    c.use(26, null);
    spawnOld(c, 1, 'Cow');
    say(c, S.ENTITY, (w) => { const b = new TextEncoder().encode(JSON.stringify({ id: 1, type: 'minecraft:goat', name: 'Goat', standIn: true })); for (const x of b) w.u8(x); });
    expect(c.being(1)!.type).toBe('goat'); expect(c.being(1)!.x).toBe(1);
  });
});
