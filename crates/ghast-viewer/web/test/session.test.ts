/** The server's messages as the page's state (session.ts), without a page: frames in, state out. */
import fs from 'node:fs';
import { beforeEach, describe, expect, it } from 'vitest';
import { PictureClock } from '../src/clock.js';
import { HURT_TICKS } from '../src/render/entity/anim.js';
import { Crowd } from '../src/render/entity/crowd.js';
import { Session, type SessionSink } from '../src/session.js';
import { EVENT, POSE, S, SELF, Writer, messages } from '../src/shared/protocol.js';
import { S2 } from '../src/shared/protocol2.js';
import { status } from './ui/messages.js';

/** What came out of the session, in order. */
let out: Array<{ type: string } & Record<string, unknown>>;
/** The versions it asked the files of. */
let assets: string[];
/** What the crowd was told: the type of the message, its length, the time of its tick. */
let told: Array<[type: number, length: number, t: number]>;
let session: Session, now: number, seen: boolean, clock: PictureClock, onlooker: { away: boolean; pose(lag: number): void };
/** The entities, told of the session as the page does it. */
let crowd: Crowd;
const say = (type: string, more: Record<string, unknown> = {}) => { out.push({ type, ...more }); };

beforeEach(() => {
  out = []; now = 1_000_000; seen = false; crowd = new Crowd();
  assets = []; told = [];
  const sink: SessionSink = {
    assets: (ref) => { assets.push(ref.id); }, world: (m) => { out.push({ ...m }); }, world1: (m) => { out.push(m); }, hasWorld: () => seen, reset: () => { say('reset'); crowd.clear(); },
    entity: (type, r, t) => { told.push([type, r.end - r.pos, t]); crowd.handle(type, r, t); }, alive: () => crowd.revive(),
    particles: (list) => say('particles', { n: list.length }), explosion: (e) => say('explosion', { radius: e.radius }),
    lightning: (x, y, z) => say('lightning', { at: [x, y, z] }), replay: (cursor, duration, speed) => say('replay', { cursor, duration, speed }),
  };
  clock = new PictureClock((at = now) => at); onlooker = { away: false, pose: () => undefined };
  session = new Session(clock, sink, onlooker);
});

/** One frame, as the socket hands it over. */
function frame(write: (w: Writer) => void): void {
  const w = new Writer();
  write(w);
  for (const [type, r] of messages(w.done())) session.handle(type, r, now);
}
function put(w: Writer, type: number, body: (w: Writer) => void = () => undefined): void { const at = w.begin(type); body(w); w.end(at); }
const json = (w: Writer, type: number, v: unknown) => put(w, type, () => { w.bytes(new TextEncoder().encode(JSON.stringify(v))); });
const pose = (w: Writer, x: number, tick: number, flags = 1) => put(w, S.POSE, () => { w.f64(now).u32(tick).f64(x).f64(64).f64(0).f32(0).f32(0).u8(flags).f32(0).f32(0).f32(0); });
const events = (w: Writer, ...list: Array<[number, number]>) => put(w, S.EVENTS, () => { w.u16(list.length); for (const [id, ev] of list) w.u32(id).u8(ev); });
const moves = (w: Writer, id: number) => put(w, S.MOVES, () => { w.u16(1).u32(id).f64(2).f64(64).f64(1).f32(0).f32(0).f32(0); });
const join = (hello: object = {}) => frame((w) => { json(w, S.HELLO, { account: 'Bot', viewDistance: 6, ...hello }); json(w, S.STATE, { inGame: true, status: 'mining', account: 'Bot', ...hello }); });

describe('session', () => {
  it('knows who plays what: HELLO and STATE set the account, the version and what goes with it', () => {
    join();
    expect([session.account, session.status, session.viewDistance, session.inGame, session.profile.family, session.worldMinY]).toEqual(['Bot', 'mining', 6, true, 'legacy', 0]);
    // a recording that started before the bot joined: only STATE names the game
    frame((w) => { json(w, S.STATE, { inGame: true, game: '26.4.1', drawnWith: '1.8.9', worldMinY: -64 }); });
    expect([session.about.game, session.profile.family, session.worldMinY, session.account]).toEqual(['26.4.1', 'modern', -64, 'Bot']);
  });

  it('has the border of the world until there is another one', () => {
    const border = { x: 0.5, z: 0.5, size: 100, warnBlocks: 5, warnTime: 15 };
    join({ protocol: 2 });
    frame((w) => { json(w, S2.BORDER, border); json(w, S2.BORDER, { ...border, size: 50 }); });
    expect(session.border).toEqual({ ...border, size: 50 });
    frame((w) => json(w, S2.BORDER, null));
    expect(session.border).toBeNull();
    frame((w) => json(w, S2.BORDER, border));
    frame((w) => put(w, S.RESET));
    expect(session.border).toBeNull();
  });

  it('says what stands over the picture', () => {
    expect(session.notice).toBe('Connecting…');
    session.connected();
    join();
    expect(session.notice).toBe('Loading the world…');
    frame((w) => pose(w, 0, 1));
    expect(session.notice).toBe('Loading the world…');
    seen = true;
    frame((w) => pose(w, 0, 2));
    expect(session.notice).toBe('');
    session.disconnected('server stopped');
    expect(session.notice).toBe('Connection closed: server stopped');
    session.connected();
    frame((w) => json(w, S.STATE, { inGame: false, message: 'Back at 9' }));
    expect(session.notice).toBe('Back at 9');
    frame((w) => json(w, S.STATE, { inGame: true }));
    expect(session.notice).toBe('Loading the world…');
  });

  it('hands the crowd what is about entities, with the time of the pose in the same frame, and forgets all of the world on a reset', () => {
    join();
    told.length = 0;
    const first = now;
    frame((w) => { pose(w, 10, 1); moves(w, 7); });
    now += 50;
    frame((w) => { pose(w, 11, 2); moves(w, 7); });
    now += 20;
    frame((w) => moves(w, 7)); // without a pose: now
    expect(told.filter(([type]) => type === S.MOVES)).toEqual([[S.MOVES, 42, first], [S.MOVES, 42, first + 50], [S.MOVES, 42, now]]);
    expect(session.bot.newest()).toMatchObject({ t: first + 50, x: 11 });
    expect(session.ticks.at(first + 75)).toBeCloseTo(2.5);
    out.length = 0;
    frame((w) => put(w, S.RESET));
    expect([session.bot.newest(), out]).toEqual([undefined, [{ type: 'reset' }]]);
  });

  it('knows of the bot itself when it is hurt, when it dies and what it looks like, whatever happens to the others', () => {
    join();
    frame((w) => { events(w, [7, EVENT.DEATH], [7, EVENT.HURT]); put(w, S.SKIN, () => { w.u32(7).u8(1).str('skins/7').str(''); }); });
    expect([session.self.death, session.self.view.hurt, session.self.skin, session.self.slim]).toEqual([0, 0, '', false]);
    frame((w) => { events(w, [SELF, EVENT.HURT], [SELF, EVENT.DEATH]); put(w, S.SKIN, () => { w.u32(SELF).u8(1).str('skins/me').str(''); }); });
    expect([session.self.death, session.self.view.hurt, session.self.skin, session.self.slim]).toEqual([1, HURT_TICKS, 'skins/me', true]);
    session.self.death = 12;
    frame((w) => events(w, [SELF, EVENT.DEATH])); // said again
    expect(session.self.death).toBe(12);
  });

  describe.each([1, 2])('a bot that dies, wire revision %i', (protocol) => {
    const health = (v: number) => (w: Writer) => {
      if (protocol === 1) { put(w, S.VITALS, () => { w.f32(v).u8(18).f32(2).u8(30).f32(0.5); }); return; }
      const [type, body] = status({ health: v });
      put(w, type, () => { w.bytes(body); });
    };
    const death = (w: Writer): void => events(w, [SELF, EVENT.DEATH]);
    /** In the picture from behind and for the view through its eyes. */
    const lies = (): boolean[] => [crowd.self.death > 0, session.self.death > 0];
    const LIES = [true, true], STANDS = [false, false];
    beforeEach(() => { join({ protocol }); frame(health(20)); });

    it('stands again after a respawn in the same dimension, of which only its health tells', () => {
      // the death may be told a tick before the health, with it on either side, or after it
      const orders: Array<Array<(w: Writer) => void>> = [[death, health(0)], [(w) => { death(w); health(0)(w); }], [(w) => { health(0)(w); death(w); }], [health(0), death]];
      for (const order of orders) {
        for (const f of order) frame(f);
        expect(lies()).toEqual(LIES);
        frame(health(0));
        expect(lies()).toEqual(LIES);
        frame(health(20));
        expect(lies()).toEqual(STANDS);
      }
    });

    it('is not raised by a health above 0 that is no change: the one from before its death', () => {
      frame(death);
      frame(health(20));
      expect(lies()).toEqual(LIES);
      frame(health(0)); frame(health(20));
      expect(lies()).toEqual(STANDS);
    });

    it('stands again in another dimension, whether its health is told or not', () => {
      for (const told of [false, true]) {
        frame(death); frame(health(0));
        expect(lies()).toEqual(LIES);
        frame((w) => { put(w, S.RESET); if (told) health(20)(w); });
        expect(lies()).toEqual(STANDS);
        frame(health(20));
        expect(lies()).toEqual(STANDS);
      }
    });

    it('stands after its respawn in a page that was opened, or connected again, while it was dead', () => {
      frame(death); frame(health(0));
      join({ protocol }); // (a new stream says nothing of the death)
      frame(health(0));
      expect(lies()).toEqual(STANDS);
      frame(health(20));
      expect(lies()).toEqual(STANDS);
      frame(death); frame(health(0));
      expect(lies()).toEqual(LIES); // and it can die again
    });
  });

  it('hands the panels what is about the bot', () => {
    join({ game: '26.4.1' });
    const before = session.panels.changes;
    expect(session.panels.held).toBeNull();
    frame((w) => { put(w, S.INVENTORY, () => { w.u8(2); for (let i = 0; i < 9; i++) w.u16(i === 2 ? 276 : 0).u16(0).u8(1); }); put(w, S.VITALS, () => { w.f32(19).u8(18).f32(2).u8(30).f32(0.5); }); });
    expect([session.panels.held, session.panels.changes]).toEqual([{ id: '#276', damage: 0, count: 1, old: true }, before + 2]);
    expect(session.panels.status).toMatchObject({ health: 19, food: 18, xpLevel: 30 });
    frame((w) => { json(w, S2.TITLE, { title: 'a', at: 1, fadeIn: 1, stay: 1, fadeOut: 1 }); put(w, S.RESET); });
    expect(session.panels.title?.title).toBe('a'); // another world, the same bot
    join(); // another connection: its stream begins with everything there is
    expect([session.panels.held, session.panels.status, session.panels.title]).toEqual([null, null, null]);
  });

  it('knows the tick of the last swing from the pose that carries it, and counts the day from the server\'s time', () => {
    join();
    frame((w) => { pose(w, 0, 7, 1 | POSE.SWING); put(w, S.TIME, () => { w.f64(now).f64(0).f64(1000); }); });
    frame((w) => pose(w, 0, 8));
    expect(session.swungAt).toBe(7);
    expect(session.timeOfDay(now + 500)).toBe(1010);
    frame((w) => put(w, S.TIME, () => { w.f64(now).f64(0).f64(-6000); })); // frozen
    expect(session.timeOfDay(now + 500)).toBe(6000);
    frame((w) => put(w, S.RESET)); // the next world may count from 0 again
    expect(session.swungAt).toBeLessThan(-10);
  });

  it('does not tilt the view for a hit nobody saw, but knows of the death', () => {
    join();
    onlooker.away = true;
    frame((w) => events(w, [SELF, EVENT.HURT], [SELF, EVENT.DEATH]));
    expect([session.self.view.hurt, session.self.death]).toEqual([0, 1]);
  });

  it('a recording that stands still has one time, a seek in it another moment, and it goes on without a jump', () => {
    join();
    const at = (): number[] => { const t = clock.serverNow(); return [Math.round(session.ticks.at(t)), Math.round(session.timeOfDay(t)), session.bot.at(t - 26, now)!.x]; };
    const time = (w: Writer, tod: number, ago = 0) => put(w, S.TIME, () => { w.f64(now - ago).f64(0).f64(tod); });
    frame((w) => { pose(w, 5, 100); time(w, 1000); });
    clock.still = true;
    now += 60_000;
    expect(at()).toEqual([100, 1000, 5]);
    // one tick on, and a long way back; the server's times of what it sends then are not to be relied on
    for (const [x, tick] of [[6, 101], [2, 20]]) {
      now += 3000;
      frame((w) => { put(w, S.POSE, () => { w.f64(now - 25_000).u32(tick).f64(x).f64(64).f64(0).f32(0).f32(0).u8(1).f32(0).f32(0).f32(0); }); time(w, 900 + tick, 400_000); });
      expect(at()).toEqual([tick, 900 + tick, x]);
    }
    clock.still = false;
    expect(at()).toEqual([20, 920, 2]);
    now += 50;
    frame((w) => pose(w, 2.5, 21));
    expect(at().slice(0, 2)).toEqual([21, 921]);
  });

  it('keeps the chests that are open, until nobody looks into them any more or their column goes', () => {
    join();
    const chest = (x: number, viewers: number) => frame((w) => put(w, S.CHESTS, () => { w.u16(1).i32(x).u8(70).i32(5).u8(viewers); }));
    out.length = 0;
    chest(-3, 1); chest(-3, 2); chest(20, 1);
    expect([...session.lids.values()]).toEqual([{ x: -3, y: 70, z: 5, viewers: 2 }, { x: 20, y: 70, z: 5, viewers: 1 }]);
    chest(20, 0);
    expect([...session.lids.keys()]).toEqual(['-3,70,5']);
    frame((w) => put(w, S.UNLOAD, () => { w.i32(-1).i32(0); }));
    expect([session.lids.size, out]).toEqual([0, [{ type: 'unload', cx: -1, cz: 0 }]]);
  });

  it('reads the bytes of the Rust server (the frames its own tests write)', () => {
    const known = JSON.parse(fs.readFileSync(new URL('../../tests/fixtures/ts_frames.json', import.meta.url), 'utf8')) as { inline: string; fx: string };
    const feed = (hex: string) => { for (const [type, r] of messages(new Uint8Array(Buffer.from(hex, 'hex')))) session.handle(type, r, now); };
    join();
    out.length = 0;
    feed(known.inline);
    feed(known.fx);
    expect(out.map(m => m.type).slice(0, 3)).toEqual(['blocks', 'reset', 'unload']);
    expect(out[0]).toMatchObject({ list: [-17, 64, 33, 16, 5, 255, -1, 0] });
    expect(out[2]).toEqual({ type: 'unload', cx: -4, cz: 9 });
    expect(out.slice(-2)).toEqual([{ type: 'particles', n: 2 }, { type: 'explosion', radius: 4 }]);
    expect([session.panels.heldSlot, session.panels.slot(36)?.id, session.panels.status?.xpLevel]).toEqual([3, '#278', 30]);
    expect(session.cracks[0]).toEqual({ x: 10, y: 70, z: -10, state: 56 << 4, stage: 4 });
  });
});

describe('session, wire revision 2', () => {
  const ref = (id: string): object => ({ id, manifest: `v2/${id}.json` });
  const world = { dimension: 'minecraft:overworld', type: 'minecraft:overworld', minY: -64, height: 384, hasSkyLight: true, hasCeiling: false, ambientLight: 0, seaLevel: 63, biomes: [{ name: 'minecraft:plains' }] };
  const i16 = (w: Writer, v: number): Writer => w.u16(v & 0xffff);

  it('asks for the files of the version as soon as it knows it, and for 1.8.9\'s when the stream is an old one', () => {
    join({ protocol: 2, game: '26.4.1', assets: ref('26.4.1') });
    expect([session.revision, session.worldMinY, session.about]).toEqual([2, 0, { game: '26.4.1', drawnWith: undefined }]);
    expect(new Set(assets)).toEqual(new Set(['26.4.1']));
    assets.length = 0;
    // the bot was not in game yet when the page came
    frame((w) => json(w, S.HELLO, { protocol: 2, account: 'Bot', viewDistance: 6 }));
    expect(assets).toEqual([]);
    frame((w) => json(w, S.STATE, { inGame: true, account: 'Bot', game: '1.12.2', assets: ref('1.12.2') }));
    expect([assets, session.profile.family]).toEqual([['1.12.2'], 'legacy']);
    assets.length = 0;
    join({ protocol: 1, game: '26.4.1', drawnWith: '1.8.9', worldMinY: -64, assets: ref('26.4.1') });
    expect([session.revision, session.worldMinY, new Set(assets)]).toEqual([1, -64, new Set(['1.8.9'])]);
  });

  it('hands on what is said of the world, with heights below zero', () => {
    join({ protocol: 2, game: '26.4.1', assets: ref('26.4.1') });
    out.length = 0;
    frame((w) => {
      json(w, S2.WORLD, world);
      put(w, S2.COLUMN, () => { w.i32(-3).i32(7).u8(1).bytes(new Uint8Array([1, 2, 3])); });
      put(w, S2.BLOCKS2, () => { w.u16(1).i32(-3).u8(0xfc).i32(7).u16(1).u16(17).u16(9); });
      put(w, S2.COLUMNS_DONE, () => { w.u16(1); });
      put(w, S2.CRACKS2, () => { i16(w.u16(1).i32(5), -60).i32(6).u8(4); });
      put(w, S2.LIDS, () => { i16(w.u16(2).i32(-40), -12).i32(120).u8(1); i16(w.i32(500), 3).i32(0).u8(1); });
      put(w, S.UNLOAD, () => { w.i32(-3).i32(7); });
    });
    expect(out.map(m => m.type)).toEqual(['world', 'chunk', 'changes', 'done', 'unload']);
    expect(out[0]).toEqual({ type: 'world', info: world, view: 6 });
    expect(out[1]).toMatchObject({ cx: -3, cz: 7, deflated: true });
    expect([...new Uint8Array(out[1].body as ArrayBuffer)]).toEqual([1, 2, 3]);
    expect(out[2]).toEqual({ type: 'changes', changes: [{ cx: -3, sy: -4, cz: 7, at: Uint16Array.of(17), states: Uint16Array.of(9) }] });
    expect(session.world).toEqual(world);
    expect(session.cracks).toEqual([{ x: 5, y: -60, z: 6, state: 0, stage: 4 }]);
    expect([...session.lids.keys()]).toEqual(['500,3,0']); // the other one went with its column
    frame((w) => put(w, S.RESET));
    expect([session.world, session.lids.size, session.cracks.length]).toEqual([null, 0, 0]);
  });

  it('says why there is no picture, until there is one', () => {
    session.connected();
    join({ protocol: 2, game: '26.4.1', assets: ref('26.4.1') });
    session.waitingFor = 'Loading the blocks of 26.4.1…';
    expect(session.message).toBe('Loading the blocks of 26.4.1…');
    session.disconnected();
    expect(session.message).toBe('Connection lost, reconnecting…');
    session.connected();
    session.waitingFor = '';
    expect(session.message).toBe('Loading the world…');
  });

  it('stops saying that it loads when the world comes after the last pose: a recording that was paused, then sought in', () => {
    join({ protocol: 2, game: '26.4.1', assets: ref('26.4.1') });
    frame((w) => pose(w, 0, 1));
    expect(session.message).toBe('Loading the world…');
    seen = true;
    expect(session.message).toBe('');
    seen = false;
    frame((w) => put(w, S.RESET));
    session.connected();
    expect(session.message).toBe('Loading the world…');
  });
});
