/** Where particles come from: the server's messages, blocks by themselves and by version, rain, entities. */
import { describe, expect, it } from 'vitest';
import { Being } from '../../src/render/entity/being.js';
import { airOf, ruleOf } from '../../src/render/particles/ambient.js';
import { Beings, type People } from '../../src/render/particles/beings.js';
import { EFLAG, KIND } from '../../src/shared/protocol.js';
import { census, dice, living, particles, seeded } from './fixture.js';

const SPRAY = { x: 0, y: 5, z: 0, spread: [0, 0, 0] as [number, number, number], speed: [0, 0, 0] as [number, number, number], count: 1, even: 0, data: {} };

describe('the server', () => {
  it('spreads particles: one that flies, or many around a place, by the bell curve or evenly', () => {
    const { s, events } = particles(26, seeded(2));
    events.spray({ ...SPRAY, name: 'end_rod', count: 0, spread: [1, 2, 3], speed: [0.5, 0.5, 0.5] });
    expect([s.pool[0].vx, s.pool[0].vy, s.pool[0].vz]).toEqual([0.5, 1, 1.5]);
    s.clear();
    events.spray({ ...SPRAY, name: 'end_rod', count: 500, spread: [2, 0, 0] });
    const mean = living(s).reduce((n, p) => n + p.x, 0) / 500, wide = Math.sqrt(living(s).reduce((n, p) => n + p.x * p.x, 0) / 500);
    expect(Math.abs(mean)).toBeLessThan(0.3); expect(wide).toBeGreaterThan(1.8); expect(wide).toBeLessThan(2.2);
    s.clear();
    events.spray({ ...SPRAY, name: 'end_rod', count: 200, even: 1, spread: [2, 0, 0], speed: [0, 0.25, 0] });
    expect(living(s).every((p) => p.x >= 0 && p.x <= 2 && p.vy === 0.25)).toBe(true);
  });

  it('gives colours, blocks and items along; before 1.13 the speed is the colour', () => {
    const high = 1 - 1e-9, { s, events, f } = particles(26, dice(high));
    events.spray({ ...SPRAY, name: 'dust', data: { color: 0xff8000, scale: 2 } });
    expect([s.pool[0].r, s.pool[0].b]).toEqual([expect.closeTo(1, 6), 0]); expect(s.pool[0].size).toBeCloseTo(0.2 * 0.75 * 2, 6);
    events.spray({ ...SPRAY, name: 'block', data: { block: f.id.oak_leaves } });
    // 0.6 of the colour leaves have in this biome
    expect([s.pool[1].sheet, s.pool[1].r, s.pool[1].b]).toEqual([102, expect.closeTo(0.12, 6), expect.closeTo(0.36, 6)]);
    events.spray({ ...SPRAY, name: 'block', data: { block: f.id.grass_block } }); expect(s.pool[2].g).toBeCloseTo(0.6, 6);
    events.spray({ ...SPRAY, name: 'item', data: { item: { id: 'minecraft:bread' } } }); expect(s.pool[3].sheet).toBe(-1);
    // something without a picture gives no particle at all
    events.spray({ ...SPRAY, name: 'block' }); events.spray({ ...SPRAY, name: 'block', data: { block: f.id.air } }); events.spray({ ...SPRAY, name: 'item' }); expect(s.count).toBe(4);
    const old = particles(8, dice(high));
    old.events.spray({ ...SPRAY, name: 'dust', count: 0, spread: [0, 1, 0], speed: [1, 1, 1] });
    expect([old.s.pool[0].r, old.s.pool[0].g, old.s.pool[0].b]).toEqual([expect.closeTo(1, 6), expect.closeTo(1, 6), 0]);
  });

  it('says that a block breaks: 4 × 4 × 4 pieces, from 1.14 on by its shape, and only once', () => {
    const { s, events, f, site } = particles();
    site.put(3, 4, 3, f.id.stone);
    events.levelEvent(2001, 3, 4, 3, f.id.stone);
    expect(census(s)).toEqual({ block: 64 }); expect(site.stateAt(3, 4, 3)).toBe(0);
    events.breaks(3, 4, 3, f.id.stone); expect(s.count).toBe(64);
    s.clear(); events.breaks(3, 5, 3, f.id.slab);
    expect(s.count).toBe(32); expect(living(s).every((p) => p.y > 5 && p.y < 5.5)).toBe(true);
    const old = particles(8);
    old.events.breaks(3, 5, 3, old.f.id.slab); expect(old.s.count).toBe(64);
  });

  it('tells of explosions: a flash, before 1.14 smoke out of every block, in 26.x where blocks are gone', () => {
    const blast = { x: 0.5, y: 5.5, z: 0.5, radius: 3, blocks: 2, particle: 'explosion_emitter', offsets: Int8Array.of(0, 0, 1, 1, 0, 0) };
    const old = particles(8); old.events.blast(blast);
    expect(census(old.s)).toEqual({ explosion_emitter: 1, poof: 2, smoke: 2 });
    const mid = particles(16); mid.events.blast(blast); for (let i = 0; i < 5; i++) mid.events.tick();
    expect(census(mid.s)).toEqual({ explosion_emitter: 1 });
    const now = particles(26); now.events.blast({ ...blast, blocks: 40, offsets: new Int8Array(0) });
    expect(now.s.count).toBe(1);
    for (let i = 0; i < 3; i++) now.events.tick();
    const { poof, smoke } = census(now.s); expect(poof + smoke).toBe(40);
  });

  it('has events of its own: a potion, a spawner, wax on all sides, a note', () => {
    const { s, events, site, f } = particles();
    events.levelEvent(2002, 0, 5, 0, 0x336699); expect(census(s).effect).toBe(100);
    s.clear(); events.levelEvent(2004, 0, 5, 0, 0); expect(census(s)).toEqual({ smoke: 20, flame: 20 });
    s.clear(); events.levelEvent(3003, 0, 5, 0, 0); expect(s.count).toBeGreaterThanOrEqual(18); expect(s.count).toBeLessThanOrEqual(30);
    s.clear(); site.put(0, 5, 0, f.id.note_block + 12); events.blockEvent(0, 5, 0, 0, 0);
    // half of the scale: sin(π) · 0.65 + 0.35
    expect(census(s)).toEqual({ note: 1 }); expect(s.pool[0].r).toBeCloseTo(0.35, 5);
    s.clear(); events.levelEvent(1031, 0, 5, 0, 0); expect(s.count).toBe(0);
  });

  it('lets a rocket go off: a shell of sparks in its colours, one burst every second tick', () => {
    const { s, events } = particles();
    events.firework(0, 10, 0, 0, 0, 0, [{ shape: 'small_ball', colors: [0xff0000], fade: [0x0000ff], trail: true }, { shape: 'minecraft:creeper', colors: [0x00ff00] }]);
    events.tick();
    // the shell of a cube of 5 × 5 × 5: 125 - 27
    expect(census(s)).toEqual({ firework: 98, flash: 1 }); expect(living(s).filter((p) => p.trail && p.r === 1 && p.fade === 0xff)).toHaveLength(98);
    events.tick(); expect(s.count).toBe(99);
    events.tick(); expect(census(s).firework).toBe(98 + 1 + 3 * 11 * 4 * 2);
    s.clear(); events.firework(0, 10, 0, 0, 0, 0, []); expect(census(s).poof).toBeGreaterThanOrEqual(2);
  });
});

describe('blocks by themselves', () => {
  /** How often a torch in the camera's block is asked in a tick. */
  const often = (era: number, away = 0): number => {
    const { s, ambient, site, f } = particles(era, seeded(9));
    site.put(away, 5, 0, f.id.torch);
    s.camera.x = 0.5; s.camera.y = 5.5; s.camera.z = 0.5;
    let n = 0;
    for (let i = 0; i < 3000; i++) { s.clear(); ambient.tick(); n += census(s).flame ?? 0; }
    return n / 3000;
  };

  it('are asked as often as the game does', () => {
    // 1000 times one of 16³ places; later 667 times one of 16³ and one of 32³
    expect(often(8)).toBeGreaterThan(1000 / 4096 * 0.88); expect(often(8)).toBeLessThan(1000 / 4096 * 1.12);
    const now = 667 / 4096 + 667 / 32768; expect(often(26)).toBeGreaterThan(now * 0.88); expect(often(26)).toBeLessThan(now * 1.12);
    // half as often eight blocks away
    expect(often(8, 8)).toBeGreaterThan(1000 / 8192 * 0.85); expect(often(8, 8)).toBeLessThan(1000 / 8192 * 1.15); expect(often(8, 17)).toBe(0);
  });

  it('do it where their flame is', () => {
    const { s, ambient, matter, f } = particles(), at = (state: number): number[][] => { s.clear(); ruleOf(matter.facts, state, 26)!(ambient, 0, 5, 0, state); return living(s).filter((p) => p.kind.grow === 2).map((p) => [p.ox, p.oy, p.oz].map((v) => +v.toFixed(2))); };
    expect(at(f.id.torch)).toEqual([[0.5, 5.7, 0.5]]);
    // one that looks north hangs on the block to the south
    expect(at(f.id.wall_torch)).toEqual([[0.5, 5.92, 0.77]]); expect(at(f.id.wall_torch + 3)).toEqual([[0.23, 5.92, 0.5]]);
    // facing north and lit; then not lit
    expect(at(f.id.furnace)[0][2]).toBe(-0.02); expect(ruleOf(matter.facts, f.id.furnace + 1, 26)).toBeNull(); expect(ruleOf(matter.facts, f.id.stone, 26)).toBeNull();
  });

  it('drip where there is a fluid over a ceiling, not through glass', () => {
    const { s, ambient, site, f } = particles(26, seeded(4)), drips = (): number => { let n = 0; for (let i = 0; i < 1500; i++) { s.clear(); ambient.tick(); n += census(s).dripping_water ?? 0; } return n; };
    site.floor = -20; s.camera.y = 5;
    site.put(0, 6, 0, f.id.water); site.put(0, 5, 0, f.id.stone);
    expect(drips()).toBeGreaterThan(5);
    expect(living(s).filter((p) => p.life === 40).every((p) => p.y < 5)).toBe(true);
    site.put(0, 5, 0, f.id.glass); expect(drips()).toBe(0);
    site.put(0, 5, 0, f.id.stone); site.put(0, 4, 0, f.id.stone); expect(drips()).toBe(0);
  });

  it('let leaves fall from 1.21.5 on, in their colour, and drops when it rains', () => {
    const run = (era: number, rain: number): Record<string, number> => {
      const { s, ambient, matter, f } = particles(era, seeded(6)), rule = ruleOf(matter.facts, f.id.oak_leaves, era)!;
      ambient.rain = rain; ambient.rainTop = () => 6;
      for (let i = 0; i < 2000; i++) rule(ambient, 0, 5, 0, f.id.oak_leaves);
      if (era === 26 && !rain) expect(s.pool[0].b).toBeCloseTo(0x99 / 255, 6);
      return census(s);
    };
    const { tinted_leaves: leaves, ...rest } = run(26, 0); expect(leaves).toBeGreaterThan(8); expect(leaves).toBeLessThan(40); expect(rest).toEqual({});
    expect(run(16, 0)).toEqual({});
    const { dripping_water: drops } = run(16, 1); expect(drops).toBeGreaterThan(90); expect(drops).toBeLessThan(180);
  });

  it('smoke in every tick over a campfire that burns', () => {
    const { s, ambient, f } = particles(26, seeded(8)), at = 3 | 4 << 4 | 5 << 8;
    for (let i = 0; i < 400; i++) ambient.steadily(new Map([['0,0,0', Uint32Array.of(at, f.id.campfire, at + 1, f.id.campfire + 1)]]), 1, 0, { x: 0, y: 0, z: 0 });
    // 0.11 of the ticks, two or three each
    const n = census(s).campfire_cosy_smoke; expect(n).toBeGreaterThan(70); expect(n).toBeLessThan(150);
    expect(living(s).every((p) => p.x > 3 && p.x < 4 && p.y >= 5 && p.z > 4 && p.z < 5)).toBe(true);
  });

  it('fill the air of a biome', () => {
    expect(airOf({ attributes: { 'minecraft:visual/ambient_particles': [{ particle: { type: 'minecraft:ash' }, probability: 0.25 }] } })).toEqual([['ash', 0.25]]);
    expect(airOf({ effects: { particle: { options: { type: 'minecraft:white_ash' }, probability: 0.5 } } })).toEqual([['white_ash', 0.5]]);
    expect(airOf({ effects: {} })).toBeNull();
    const { s, ambient } = particles(26, seeded(8)), world = (name: string): void => ambient.world({ type: 'minecraft:the_nether', biomes: [{ name }] } as never);
    world('minecraft:warped_forest'); s.camera.y = 5; ambient.tick(); expect(census(s).warped_spore).toBeGreaterThan(50);
    s.clear(); world('minecraft:plains'); ambient.tick(); expect(s.count).toBe(0);
  });
});

describe('rain', () => {
  it('splashes on what it falls on, by its strength; smoke on lava', () => {
    const { s, ambient, site, f } = particles();
    site.floor = 4; s.camera.y = 5; ambient.rainTop = () => 4;
    ambient.rain = 1; ambient.tick(); expect(census(s)).toEqual({ rain: 99 }); expect(living(s).every((p) => p.y === 4 && Math.abs(p.x) <= 11)).toBe(true);
    s.clear(); ambient.rain = 0.5; ambient.tick(); expect(s.count).toBe(24);
    s.clear(); s.level = 1; ambient.rain = 1; ambient.tick(); expect(s.count).toBe(49);
    s.clear(); s.level = 2;
    for (let x = -11; x < 11; x++) for (let z = -11; z < 11; z++) site.put(x, 3, z, f.id.lava);
    ambient.tick(); expect(census(s).smoke).toBe(99);
    s.clear(); ambient.rainTop = () => -1; ambient.tick(); expect(census(s).rain).toBeUndefined();
  });
});

/** Some of 1.12.2's numbers. */
const NUMBERS: string[] = Object.assign([], { 15: 'entity_effect', 29: 'cloud', 42: 'dragon_breath' });

describe('entities', () => {
  function crowd(era = 26): ReturnType<typeof particles> & { beings: Beings; add(type: string, more?: Partial<Being>, kind?: number): Being } {
    const all = new Map<number, Being>(), self = new Being(0, KIND.PLAYER, 'player', era), people: People = { self, all: () => [self, ...all.values()], being: (id) => all.get(id) }, p = particles(era, seeded(12));
    self.y = 5;
    return { ...p, beings: new Beings(p.s, () => people, () => p.site, p.events, era < 13 ? NUMBERS : undefined), add: (type, more = {}, kind = KIND.MOB) => { const b = Object.assign(new Being(all.size + 1, kind, type, era), { y: 5, ...more }); all.set(b.id, b); return b; } };
  }

  it('give off what is theirs in every tick', () => {
    const { s, beings, add } = crowd();
    add('enderman'); add('blaze'); add('cow');
    beings.tick(); expect(census(s)).toEqual({ portal: 2, large_smoke: 2 });
  });

  it('throw up the ground when they run, and water when they fall in', () => {
    const { s, beings, add, site, f } = crowd(), runner = add('player', { flags: EFLAG.SPRINT, y: 0 }, KIND.PLAYER);
    beings.tick(); expect(census(s)).toEqual({ block: 1 }); expect(s.pool[0].sheet).toBe(101);
    s.clear(); runner.flags = 0;
    site.put(0, 0, 0, f.id.water); beings.tick();
    // 1 + 20 · its width of each
    expect(census(s)).toEqual({ bubble: 13, splash: 13 });
    s.clear(); beings.tick(); expect(s.count).toBe(0);
  });

  it('show their potions: by effect, before in one colour', () => {
    const { s, beings, add } = crowd(), b = add('zombie', { meta: { effect_particles: [{ name: 'minecraft:entity_effect', color: 0xff0000 }] } });
    for (let i = 0; i < 400; i++) beings.tick();
    expect(s.count).toBeGreaterThan(70); expect(s.count).toBeLessThan(130); expect(s.pool[0].g).toBe(0);
    s.clear(); b.meta = { effect_color: 0x00ff00 };
    for (let i = 0; i < 400; i++) beings.tick();
    expect(s.count).toBeGreaterThan(160); expect(s.pool[0].g).toBe(1);
  });

  it('do what the server says of them: hearts, blows, a puff at the end', () => {
    const { s, beings, add, f } = crowd(), wolf = add('wolf'), egg = add('snowball', {}, KIND.OBJECT);
    beings.event(wolf.id, 128 + 7); expect(census(s)).toEqual({ heart: 7 });
    s.clear(); beings.event(wolf.id, 128 + 60); expect(census(s)).toEqual({ poof: 20 });
    s.clear(); beings.event(wolf.id, 4); beings.tick(); beings.tick(); const hits = census(s).crit; beings.tick(); expect(census(s).crit).toBe(hits);
    // (half of a cube is in the ball: 16 · 0.52 in each of three ticks)
    expect(hits).toBeGreaterThan(14); expect(hits).toBeLessThan(36);
    s.clear(); beings.event(egg.id, 2); expect(s.count).toBe(0); // no picture of a snowball here
    void f;
  });

  describe('clouds of potions and dragons', () => {
    const POTION = 0x3366ff, BLUE = '0.2 0.4 1.0', BLACK = '0.0 0.0 0.0';
    /** What a cloud of radius 2 is made of after a tick: the types, how many, their colours. */
    function cloud(era: number, meta: Record<string, unknown>): { names: string[]; count: number; colors: string[] } {
      const { s, beings, add } = crowd(era), names = new Set<string>(), make = s.add.bind(s);
      s.add = (name, ...rest) => { names.add(name); return make(name, ...rest); };
      add('area_effect_cloud', { meta: { radius: 2, ...meta } }, KIND.OBJECT);
      beings.tick();
      return { names: [...names], count: s.count, colors: [...new Set(living(s).map((p) => [p.r, p.g, p.b].map((v) => v.toFixed(1)).join(' ')))] };
    }
    const swirls = { names: ['entity_effect'], count: 13, colors: [BLUE] }, nothing = { names: [], count: 0, colors: [] };
    const breathes = (c: ReturnType<typeof cloud>): void => { expect([c.names, c.count]).toEqual([['dragon_breath'], 13]); expect(c.colors).not.toContain(BLACK); };

    it('are told by a number in 1.12.2', () => {
      expect(cloud(12, { particle: 15, effect_color: POTION })).toEqual(swirls);
      breathes(cloud(12, { particle: 42, effect_color: 0 }));
      // a number nobody knows: its own colour, or nothing
      expect(cloud(12, { particle: 99, effect_color: POTION })).toEqual(swirls);
      expect(cloud(12, { particle: 99, effect_color: 0 })).toEqual(nothing);
    });

    it('are told by name in 1.16.5, with the colour beside it', () => {
      expect(cloud(16, { particle: { name: 'entity_effect' }, effect_color: POTION })).toEqual(swirls);
      breathes(cloud(16, { particle: { name: 'minecraft:dragon_breath' }, effect_color: 0 }));
      expect(cloud(16, { effect_color: POTION })).toEqual(swirls);
      expect(cloud(16, { effect_color: 0 })).toEqual(nothing);
    });

    it('are told by name with the colour in it in 26.x', () => {
      expect(cloud(26, { particle: { name: 'entity_effect', color: POTION } })).toEqual(swirls);
      breathes(cloud(26, { particle: { name: 'dragon_breath', power: 1 } }));
      expect(cloud(26, {})).toEqual(nothing);
      expect(cloud(26, { particle: { name: 'entity_effect' } })).toEqual(nothing);
    });
  });

  it('puff by themselves when they are dead, before 1.17', () => {
    const { s, beings, add } = crowd(8), pig = add('Pig', { death: 18 });
    beings.tick(); expect(s.count).toBe(0);
    pig.death = 19; beings.tick(); pig.death = 20; beings.tick(); expect(census(s)).toEqual({ poof: 20 });
  });

  it('drop crumbs of what they eat, five every fourth tick from the eighth on', () => {
    const { s, beings, add } = crowd();
    add('player', { flags: EFLAG.USE, gear: { main: { id: 'minecraft:bread' } } }, KIND.PLAYER);
    for (let i = 0; i < 7; i++) beings.tick();
    expect(s.count).toBe(0);
    beings.tick(); expect(census(s)).toEqual({ item: 5 }); beings.tick(); expect(s.count).toBe(5);
  });
});
