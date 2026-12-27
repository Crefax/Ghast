/// <reference lib="dom" />
/** The whole page (app.ts) against a scripted server, in the stand-in browser of page.ts. */
import { afterAll, beforeAll, describe, expect, it, vi } from 'vitest';
import { Extras } from '../src/extras/index.js';
import { NewBuild } from '../src/newbuild.js';
import { S, encodeColumn } from '../src/shared/protocol.js';
import { S2 } from '../src/shared/protocol2.js';
import { HEAD } from '../src/world/schedule.js';
import { Socket, complaints, epoch, hello, inGame, json, last, message, open, page, picture, pose, say, spawn, text, toWorker, world } from './page.js';

const chunk = (cx: number) => message(S2.COLUMN, (w) => { w.i32(cx).i32(0).u8(0); });
const entities = (): number[] => (window as any).__viewerEntities().map((e: { id: number }) => e.id);
/** The columns the worker holds after what the page posted. */
function columns(): number[] {
  const held = new Set<number>();
  for (const m of toWorker) {
    if (m.type === 'reset' || m.type === 'world') held.clear();
    else if (m.type === 'chunk') held.add(m.cx!);
    else if (m.type === 'column') held.add(m.column!.cx);
    else if (m.type === 'unload') held.delete(m.cx!);
  }
  return [...held];
}

beforeAll(() => open());
afterAll(() => { vi.restoreAllMocks(); });

describe('page: a new connection', () => {
  it('starts from an empty world, whatever the old one left', async () => {
    const first = Socket.last;
    expect(first.url).toBe('ws://127.0.0.1/ws?mode=fp&proto=2');
    first.open();
    first.frame(hello(), inGame(), world(), spawn(7), spawn(8));
    first.frame(chunk(1));
    first.frame(chunk(2));
    expect([entities(), toWorker]).toEqual([[7, 8], []]);
    // the data of the version is there: what has waited for it goes out, in order
    await vi.waitFor(() => expect(last('init')?.id).toBe('26.4.1'));
    expect(toWorker.map(m => m.type).filter(t => t !== 'want')).toEqual(['init', 'box', 'world', 'chunk', 'chunk']);
    expect(columns()).toEqual([1, 2]);

    // while the page is away, entity 7 leaves and column 1 goes out of range; the new stream never knew them
    first.drop();
    vi.advanceTimersByTime(500);
    const second = Socket.last;
    expect(second).not.toBe(first);
    second.open();
    second.frame(hello(), inGame(), world(), spawn(8));
    second.frame(chunk(2));
    expect([entities(), columns()]).toEqual([[8], [2]]);
    expect(toWorker.filter(m => m.type === 'init')).toHaveLength(1); // the same version
  });
});

describe('page: the worker', () => {
  const signs = (): number => (window as any).__viewerStats().signs;
  const sign = (cx: number) => ({ type: 'tiles', cx, cz: 0, tiles: [{ x: cx * 16, y: 64, z: 0, state: 1, data: { kind: 'sign', front: { lines: ['a', '', '', ''] } } }] });

  it('what it still had under way for the old world is dropped after a reset', () => {
    say(sign(1));
    expect(signs()).toBe(1);
    const before = epoch();
    Socket.last.frame(message(S.RESET));
    expect(signs()).toBe(0);
    say({ ...sign(2), epoch: before }); // decoded before the worker saw the reset
    expect(signs()).toBe(0);
    Socket.last.frame(world());
    say({ ...sign(2), epoch: before });
    expect(signs()).toBe(0);
    say(sign(3));
    expect(signs()).toBe(1);
  });
});

describe('page: a picture', () => {
  it('is taken through the bot\'s eyes, or from where a tool puts the camera', () => {
    Socket.last.frame(inGame('mining'), spawn(7), pose(100.5, 50, -20.5));
    picture();
    expect([text('info'), text('status'), text('coords'), text('state')]).toEqual(['Bot · 26.4.1', 'mining', 'XYZ 100.5 50.0 -20.5', 'Loading the world…']);
    expect(last('camera')).toMatchObject({ x: 100.5, y: 50 + 1.62, z: -20.5 });
    window.__viewerCam!(10, -50, 20, 1, 0.5);
    picture();
    expect(last('camera')).toMatchObject({ x: 10, y: -50, z: 20 });
    expect(window.__viewerStats!()).toMatchObject({ mode: 'free', inGame: true, entities: 1, width: 100, sections: 0 });
  });

  it('has the first meshes, and then nothing stands over it', () => {
    const heads = new Int32Array(HEAD), words = new Uint32Array(16);
    heads.set([0, 1, 1, 1, 0, 1, 0, 0, -1, 0, 0]);
    say({ type: 'links', cx: 0, cz: 1, links: new Uint16Array(24).fill(0xffff), drawn: new Uint8Array(24).fill(1) });
    say({ type: 'meshes', words: words.buffer, heads, count: 1 });
    picture();
    expect([text('state'), window.__viewerStats!().sections]).toEqual(['', 1]);
    expect(last('recycle')).toMatchObject({ words: words.buffer }); // the worker gets its buffer back
    Socket.last.frame(json(S.STATE, { inGame: false, message: 'Waiting' }));
    picture();
    expect(text('state')).toBe('Waiting');
  });
});

describe('page: a recording of wire revision 1', () => {
  it('is drawn with the blocks of 1.8.9, in the heights of its world', async () => {
    const game = { game: '26.4.1', drawnWith: '1.8.9', worldMinY: -64 };
    toWorker.length = 0;
    Socket.last.frame(json(S.HELLO, { account: 'Bot', viewDistance: 8, ...game }), json(S.STATE, { inGame: true, status: '', ...game }), pose(100.5, 114, -20.5), message(S.SPAWN, (w) => {
      w.u32(9).u8(3).str('Zombie').str('').f64(1).f64(64).f64(1).f32(0).f32(0).f32(0).f32(0.6).f32(1.95).u16(0).u16(0).u16(0);
    }));
    const section = new Uint8Array(12288).map((_, i) => (i < 8192 && !(i & 1) ? 16 : 0)), body = encodeColumn([section], new Uint8Array(256), true);
    Socket.last.frame(message(S.CHUNK, (w) => { w.i32(4).i32(0).u8(0).bytes(body); }));
    await vi.waitFor(() => expect(last('column')).toBeDefined());
    expect(last('init').id).toBe('1.8.9');
    expect(last('world')).toMatchObject({ minY: 0, height: 256, sky: true });
    expect([columns(), entities()]).toEqual([[4], [9]]);
    window.__viewerCam!(10, -50, 20, 1, 0.5);
    picture();
    expect([text('info'), text('coords')]).toEqual(['Bot · 26.4.1 (drawn with 1.8.9 assets)', 'XYZ 100.5 50.0 -20.5']);
    expect(last('camera')).toMatchObject({ x: 10, y: 14, z: 20 }); // world −50 is row 14
  });

});

describe('page: an updated bot', () => {
  /** A new connection to a server with this page, and some pictures. */
  const meet = (build?: string): number => { Socket.last.frame(hello({ build })); picture(); picture(); return page.loads; };

  it('has another page: this one loads again where it was, once for each, and not without need', () => {
    expect([meet(), meet('a1')]).toEqual([0, 0]);
    window.__viewerCam!(10, 70, 20, 1, 0.5);
    picture();
    Socket.last.frame(json(S.STATE, { inGame: false, message: 'Restarting' })); // (so it goes before an update)
    picture();
    Socket.last.frame(hello({ build: 'b2' }));
    vi.advanceTimersByTime(60_000);
    expect(page.loads).toBe(0); // in the background: no pictures
    picture();
    expect([page.loads, page.url]).toEqual([1, '/?mode=free&cam=10%2C70%2C20%2C1%2C0.5&back=']);
    // the browser had the old page in its cache
    expect([meet('b2'), meet('b2'), meet('a1')]).toEqual([1, 1, 1]);
  });

  it('does not end a film, nor the saving of it', () => {
    const filming = vi.spyOn(Extras.prototype, 'filming', 'get').mockReturnValue(true);
    expect(meet('c3')).toBe(1);
    filming.mockReturnValue(false);
    picture();
    expect(page.loads).toBe(1);
    vi.advanceTimersByTime(10_000);
    picture(); picture();
    expect(page.loads).toBe(2);
  });

  it('means nothing to a page that does not know its own', () => {
    let loads = 0;
    const b = new NewBuild(undefined, () => false, () => { loads++; });
    b.said('d4'); b.frame(1);
    expect(loads).toBe(0);
  });
});

describe('page: all of this', () => {
  it('made the page complain of nothing', () => { expect(complaints).toEqual([]); });
});
