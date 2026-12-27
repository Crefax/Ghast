/// <reference lib="dom" />
/**
 * The whole page through what happens to one that is open for hours: files that do not come, a tab in the background, a
 * recording that is paused, lost connections, a lost WebGL context.
 */
import { afterAll, beforeAll, describe, expect, it, vi } from 'vitest';
import { NO_ENTITIES } from '../src/render/entity/cast.js';
import { FrameBuilder, type Frame } from '../src/render/frame.js';
import { C, EVENT, S } from '../src/shared/protocol.js';
import { UrlOptions } from '../src/ui/options.js';
import { ReplayUi } from '../src/ui/replay.js';
import { Socket, asked, complaints, files, hello, inGame, last, listeners, message, missing, open, page, picture, pose, spawn, world } from './page.js';

const FILES = { entities: 'entities.json', particles: 'particles.json', particleAtlas: 'particles.png', gui: 'gui.json', skyPack: 'sky.bin', screenPack: 'screen.bin' };
/** Those that do not come at first. */
const LATE = ['entities.json', 'particles.json', 'sky.bin'];
const times = (file: string): number => asked.filter((f) => f === file).length;
const stats = (): Record<string, any> => window.__viewerStats!() as Record<string, any>;
/** The server's word about the recording. */
const at = (cursor: number, speed: number) => message(S.REPLAY, (w) => { w.f64(cursor).f64(3_600_000).f32(speed).f64(0); });
const built = vi.spyOn(FrameBuilder.prototype, 'build');
const events = (...list: Array<[number, number]>) => message(S.EVENTS, (w) => { w.u16(list.length); for (const [id, ev] of list) w.u32(id).u8(ev); });
/** What the page wished for: speed and place. */
const wishes = (): number[][] => Socket.last.sent.filter((v) => v.getUint8(0) === C.REPLAY).map((v) => [v.getFloat64(1, true), v.getFloat64(9, true)]);
const begin = (): void => { Socket.last.open(); Socket.last.frame(hello()); };

beforeAll(async () => {
  Object.assign(files, { 'entities.json': NO_ENTITIES, 'particles.json': { w: 8, h: 8, sprites: { dot: [0, 0, 8, 8] }, particles: { flame: ['dot'], smoke: ['dot'] } }, 'particles.png': new ArrayBuffer(8), 'gui.json': { atlases: [], sprites: {}, images: {} }, 'sky.bin': new ArrayBuffer(8), 'screen.bin': new ArrayBuffer(8) });
  for (const f of LATE) missing.add(f);
  await open('?replay=a&t=5000&speed=2', FILES);
});
afterAll(() => { vi.restoreAllMocks(); });

describe('a page that is open for hours', () => {
  it('asks again for the files that did not come, and complains once', async () => {
    begin();
    Socket.last.frame(inGame(), world(), pose(0, 64, 0), at(5000, 2));
    await vi.waitFor(() => expect(last('init')).toBeDefined());
    await vi.advanceTimersByTimeAsync(4000);
    expect([LATE.map(times), times('screen.bin')]).toEqual([[1, 1, 1], 0]);
    await vi.advanceTimersByTimeAsync(1500);
    expect(LATE.map(times)).toEqual([2, 2, 2]);
    missing.clear();
    await vi.advanceTimersByTimeAsync(60_000);
    expect([LATE.map(times), times('screen.bin')]).toEqual([[3, 3, 3], 1]);
    const about = (what: string): number => complaints.filter(([t]) => String(t).startsWith(what)).length;
    expect(['entities', 'particles', 'pictures'].map(about)).toEqual([1, 1, 1]);
  });

  it('shows nothing of what happened while it was in the background, only what is there', () => {
    for (let i = 0; i < 3; i++) picture();
    Socket.last.frame(message(S.LIGHTNING, (w) => { w.f64(0).f64(64).f64(0); }));
    expect(stats().bolts).toBe(1);
    for (let i = 0; i < 200; i++) picture();
    expect(stats().bolts).toBe(0);
    vi.advanceTimersByTime(5000);
    for (let id = 100; id < 200; id++) Socket.last.frame(message(S.LIGHTNING, (w) => { w.f64(0).f64(64).f64(0); }), spawn(id), events([id, EVENT.DEATH]), message(S.REMOVE, (w) => { w.u16(1).u32(id); }));
    Socket.last.frame(spawn(7));
    expect([stats().bolts, stats().entities]).toEqual([0, 1]);
  });

  it('nor what had waited while it was frozen, when that comes after the first picture', () => {
    const bolt = message(S.LIGHTNING, (w) => { w.f64(0).f64(64).f64(0); }), dies = (id: number) => [spawn(id), events([id, EVENT.DEATH]), message(S.REMOVE, (w) => { w.u16(1).u32(id); })];
    picture();
    for (let ago = 60; ago > 1; ago--) Socket.last.frame(pose(0, 64, 0, 2000 - ago * 20, ago * 1000), bolt, ...dies(300 + ago));
    picture();
    expect([stats().bolts, stats().entities]).toEqual([0, 1]);
    Socket.last.frame(pose(0, 64, 0, 2000), bolt); // that is now
    expect(stats().bolts).toBe(1);
    for (let i = 0; i < 200; i++) picture();
  });

  it('stands still with a recording, and goes on from there', () => {
    /** The server's time and the bot's tick of the last picture. */
    const shown = (): number[] => { const f = built.mock.results.at(-1)!.value as Frame; return [f.serverNow, f.tick]; };
    Socket.last.frame(pose(1, 64, 0, 500));
    picture();
    Socket.last.frame(at(60_000, 0));
    picture();
    const [now, tick] = shown();
    vi.advanceTimersByTime(600_000);
    picture();
    expect(shown()).toEqual([now, tick]);
    Socket.last.frame(at(60_000, 4));
    picture();
    expect(shown()[0] - now).toBeCloseTo(16, 0);
    expect(shown()[1] - tick).toBeLessThan(2);
  });

  it('stops the clock with the wish for another moment, whatever the server said before it had the wish', () => {
    const clock = { still: false }, ui = new ReplayUi(() => undefined, 'a', clock);
    const stands = (cursor: number, speed: number): boolean => { ui.update(cursor, 60_000, speed, 0); return clock.still; };
    expect(stands(1000, 2)).toBe(false);
    ui.control(0, 5000);
    expect(clock.still).toBe(true);
    expect([stands(1500, 2), stands(5000, 0)]).toEqual([true, true]);
    ui.control(Number.NaN, 9000);
    expect(stands(9000, 0)).toBe(true);
    ui.toggle();
    expect(clock.still).toBe(true); // until the server plays
    expect(stands(9000, 2)).toBe(false);
    expect([new ReplayUi(() => undefined, 'a', clock, 0).place, clock.still]).toEqual([null, true]); // ?speed=0
  });

  it('goes on in a recording where it was when the connection comes back', () => {
    Socket.last.frame(at(90_000, 4));
    const lose = (): void => { Socket.last.drop(); vi.advanceTimersByTime(10_000); begin(); };
    lose();
    expect(wishes()).toEqual([[4, 90_000]]);
    Socket.last.frame(at(5000, 2)); // the server begins where the URL says
    lose(); // and is gone again before it had the wish
    expect(wishes()).toEqual([[4, 90_000]]);
    Socket.last.frame(at(5000, 2), at(90_000, 4), at(120_000, 0));
    lose();
    expect(wishes()).toEqual([[0, 120_000]]);
    // it went on from there; the first word after the wish was late
    Socket.last.frame(at(121_000, 0), at(900_000, 8));
    lose();
    expect(wishes()).toEqual([[8, 900_000]]);
    Socket.last.frame(at(900_000, 8));
  });

  it('loads again after a lost context where it was, a second time only a minute later and when it is seen', () => {
    Socket.last.frame(at(120_000, 0), inGame(), pose(0, 64, 0));
    window.__viewerCam!(1.5, 70, -2, 0.5, 0);
    picture();
    const lose = (): void => listeners.get('webglcontextlost')!({ preventDefault: () => undefined });
    lose();
    expect(page.url).toBe('');
    vi.advanceTimersByTime(3000);
    expect(page.loads).toBe(1);
    // the page that loads has all of it, and leaves in the address bar what was there: F5 begins as the person wanted it
    const own = location.search;
    location.search = page.url.slice(1);
    const q = new UrlOptions().q;
    expect(Object.fromEntries(q)).toEqual({ replay: 'a', t: '120000', speed: '0', mode: 'free', cam: '1.5,70,-2,0.5,0' });
    expect([page.url, own]).toEqual(['/?replay=a&t=5000&speed=2', '?replay=a&t=5000&speed=2']);
    location.search = own;
    page.hidden = true;
    lose();
    vi.advanceTimersByTime(59_000);
    expect(page.loads).toBe(1);
    vi.advanceTimersByTime(60_000);
    expect(page.loads).toBe(1);
    page.hidden = false;
    listeners.get('visibilitychange')!({});
    expect(page.loads).toBe(2);
  });
});
