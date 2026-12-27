/// <reference lib="dom" />
/** The extras as they stand on the page (src/extras/index.ts), with elements that only keep what they are told (dom.ts). */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { CameraControl, type View } from '../src/camera.js';
import { MapPanel } from '../src/extras/map.js';
import { Extras, type ExtrasParts } from '../src/extras/index.js';
import { DRAW } from '../src/extras/plans.js';
import type { Frame } from '../src/render/frame.js';
import { Reader, S } from '../src/shared/protocol.js';
import { S2 } from '../src/shared/protocol2.js';
import { Fonts } from '../src/ui/text.js';
import { Track } from '../src/track.js';
import { Settings } from '../src/ui/choices.js';
import { Keys } from '../src/ui/keys.js';
import { PanelState } from '../src/ui/state.js';
import { Node, browser, nothing } from './dom.js';

let body: Node;
beforeEach(() => { vi.useFakeTimers(); body = browser(); });
afterEach(() => { vi.useRealTimers(); vi.unstubAllGlobals(); });

/** The page around the extras; `set`: which are on. */
function page(set: string, more: object = {}) {
  const canvas = new Node('canvas'), side = new Node('div'), camera = new CameraControl(canvas as unknown as HTMLElement, 'fp'), keys = new Keys(window);
  const settings = new Settings({ get: () => null, set: () => undefined }, new URLSearchParams({ set }));
  const session = { bot: new Track(100, 70, 50, 1), worldMinY: 0, world: null, viewDistance: 8, account: 'Birch', about: { game: '26.4.1' }, inGame: true, revision: 2, panels: new PanelState() };
  const being = { player: true, kind: 1, type: 'player', meta: { name: 'Amber' }, x: 5, y: 64, z: 5, width: 0.6, height: 1.8, scale: 1, headYaw: 0, pitch: 0, is: () => false };
  const members = new Map([[7, { being, vehicle: 0, track: { at: () => being } }]]);
  const bot: View = { x: 0, y: 64, z: 0, yaw: 0, pitch: 0 };
  const frame = { cam: { ...bot }, eye: { ...bot }, self: { pose: bot }, viewProj: new Float32Array([1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 1, 0, 0, 0, 1]), mode: 'fp', now: 0, serverNow: 0, width: 200, height: 200, fov: 1.2, delay: 0 } as unknown as Frame;
  const hidden: Array<number | null> = [];
  const parts = {
    gl: nothing(), canvas, settings, keys, camera, session, store: { get: () => null, set: () => undefined }, replay: { name: null, head: { now: 0, jumped: false } },
    scene: { link: { info: null, heights: new Map(), ask: async () => null }, box: { cast: () => null } },
    crowd: () => ({ members }), frame, hide: (id: number | null) => { hidden.push(id); }, side, hidden: () => false, second: () => undefined,
  } as unknown as ExtrasParts;
  body.append(canvas);
  Object.assign(parts, { ui: { fonts: new Fonts(), icons: { version: 0, animated: () => false, name: () => undefined, rarity: () => 0, draw: () => undefined } } }, more);
  const extras = new Extras(parts);
  let now = 0;
  return {
    extras, side, camera, session, hidden, settings,
    /** One picture, so many ms after the last one. */
    picture(after = 16) { now += after; Object.assign(frame, { now, serverNow: now, mode: camera.mode }); frame.cam = camera.update(0.016, bot); extras.before(frame); extras.draw(frame); extras.after(frame); },
    /** The extras have it first, then the session. */
    message(type: number, body: object | null | Uint8Array = {}) {
      const b = body instanceof Uint8Array ? body : new TextEncoder().encode(JSON.stringify(body));
      extras.message(type, new Reader(b, 0, b.length));
      session.panels.handle(type, new Reader(b, 0, b.length));
    },
  };
}

describe('the large map', () => {
  it('has a button that closes it, and tells a finger what a finger can do', () => {
    body = browser(true);
    const map = new MapPanel({ link: { info: { biomes: [] } as never, heights: new Map(), ask: async () => null }, book: () => ({}) as never, people: () => [], resized: () => undefined });
    (map.corner as unknown as Node).click();
    map.update({ now: 1000, bot: { x: 0, y: 64, z: 0, yaw: 0, pitch: 0 }, cam: null, view: 8, below: 0 });
    const box = body.find('#map')!;
    expect(box.find('p')!.textContent).toMatch(/two fingers/);
    expect(box.find('p')!.textContent).not.toMatch(/wheel|Esc/);
    box.find('button')!.click();
    expect([map.open, body.find('#map')]).toEqual([false, undefined]);
  });
});

describe('following somebody', () => {
  it('in the first person, then the free camera: that player is seen again', () => {
    const p = page('follow:1');
    p.extras.look(p.extras.people.get(7)!);
    p.picture();
    expect(p.hidden.at(-1)).toBe(7);
    p.camera.setMode('free', { x: 0, y: 70, z: 0, yaw: 0, pitch: 0 });
    p.picture();
    expect(p.hidden.at(-1)).toBeNull();
    const calls = p.hidden.length;
    p.picture();
    expect(p.hidden.length).toBe(calls); // (once is enough)
    p.camera.setMode('fp');
    p.picture();
    expect(p.hidden.at(-1)).toBe(7);
  });
});

describe('what the bot plans', () => {
  const spot = (text: string) => ({ layers: { spots: { marks: [{ at: [1, 64, 5], text }] } } }), labels = (): string[] | undefined => body.find('#labels')?.shown;

  it('leaves with the world, its labels too', () => {
    const p = page('');
    p.message(DRAW, spot('Chest'));
    p.picture();
    expect(labels()).toEqual(['Chest']);
    p.extras.reset();
    expect(labels() ?? []).toEqual([]);
    p.message(DRAW, spot('Furnace'));
    p.picture();
    expect(labels()).toEqual(['Furnace']);
  });

  it('is on by default and costs nothing before the first layer and after the last', () => {
    const touched: string[] = [], gl = new Proxy(nothing(), { get: (t, k) => { touched.push(String(k)); return t[k]; } });
    const hidden = vi.fn(() => false), p = page('', { gl, hidden }), head = document.head as unknown as Node;
    const nothingThere = () => [labels(), head.children.length, touched.length, hidden.mock.calls.length];
    p.picture(); p.message(S.TIME); p.message(DRAW, { layers: {} }); p.picture();
    expect(nothingThere()).toEqual([undefined, 0, 0, 0]);
    p.message(DRAW, spot('Chest'));
    p.picture();
    expect([labels(), touched.includes('createProgram')]).toEqual([['Chest'], true]);
    p.message(DRAW, { layers: { spots: null } });
    const [gone, , calls, asked] = nothingThere();
    expect([gone, touched.includes('deleteBuffer')]).toEqual([undefined, true]);
    p.picture(); p.picture();
    expect([touched.length, hidden.mock.calls.length]).toEqual([calls, asked]);
    // switched off it stays off
    p.settings.set('plans', 0);
    p.message(DRAW, spot('Chest'));
    expect(labels()).toBeUndefined();
  });

  it('stands right over the picture and under everything else, with the nearest labels only', () => {
    const p = page(''), hud = new Node('div');
    body.append(hud);
    p.message(DRAW, { layers: { a: { marks: Array.from({ length: 256 }, (_, i) => ({ at: [0, 64, 256 - i], text: `m${256 - i}` })) } } });
    p.picture();
    expect([body.children[1].id, body.children.indexOf(hud)]).toEqual(['labels', 2]);
    expect([body.find('#labels')!.children.length, labels()!.at(-1), labels()!.length]).toEqual([40, 'm1', 40]);
  });
});

describe('a film', () => {
  it('is known to the page while it is recorded', () => {
    const p = page('capture:1'), film = (p.extras as unknown as { film: { film: unknown } }).film;
    expect(p.extras.filming).toBe(false);
    film.film = { recorder: { stop: () => { film.film = null; } } };
    expect(p.extras.filming).toBe(true);
    p.settings.set('capture', 0);
    expect(p.extras.filming).toBe(false);
  });
});

describe('items in and out', () => {
  const wheat = (count: number) => ({ id: 'minecraft:wheat', count });
  const shown = (p: ReturnType<typeof page>): string[] => { p.picture(1000); return p.side.find('.items-list')!.shown; };

  it('counts while no picture is made, and shows lines and totals', () => {
    const p = page('itemlog:1');
    p.message(S2.INVENTORY2, { clear: true, held: 0, slots: { 36: wheat(4) } });
    p.message(S2.WINDOW, { clear: true, id: 1, kind: 'minecraft:generic_9x3', title: { text: 'Farm' }, size: 63 });
    vi.advanceTimersByTime(1000);
    expect([shown(p), p.side.find('.items-note')!.textContent]).toEqual([[], 'Nothing yet']);
    // half an hour in a hidden tab: 60 in, and all of it out again at the end
    for (let i = 1; i <= 60; i++) { p.message(S2.INVENTORY2, { slots: { 36: wheat(4 + i) } }); for (let t = 0; t < 30; t++) { vi.advanceTimersByTime(1000); p.message(S.TIME); } }
    p.message(S2.INVENTORY2, { slots: { 36: null } });
    p.message(S2.WINDOW, { slots: { 0: wheat(64) } });
    vi.advanceTimersByTime(5000); // (only the timer)
    expect(shown(p).slice(0, 4)).toEqual(['Wheat', '5 s ago · to Farm', '-64', 'Wheat']);
    p.side.button('Totals')!.click();
    expect(shown(p)).toEqual(['Wheat', '120/h in, 128/h out', '+60', '-64']);
    expect(p.side.find('.items-note')!.textContent).toBe('Watched for 30 min');
    p.side.button('Start again')!.click();
    expect([shown(p), p.side.find('.items-note')!.textContent]).toEqual([[], 'Watched for 0 s']);
  });

  it('says so where a recording knows only the hotbar, and leaves nothing when it is switched off', () => {
    const p = page('itemlog:1');
    p.session.revision = 1;
    expect([shown(p), p.side.find('.items-note')!.textContent]).toEqual([[], expect.stringMatching(/old recording/)]);
    p.settings.set('itemlog', 0);
    vi.advanceTimersByTime(1000);
    expect([p.side.children.length, vi.getTimerCount()]).toEqual([0, 0]);
  });

  it('in a recording a jump does not count, and the time is the recording\'s', () => {
    const head = { now: 0, jumped: true }, p = page('itemlog:1', { replay: { name: 'a', head } });
    p.message(S2.INVENTORY2, { clear: true, held: 0, slots: { 36: wheat(4) } });
    head.jumped = false;
    p.message(S.TIME);
    head.now = 1000; p.message(S2.INVENTORY2, { slots: { 36: wheat(5) } });
    head.now = 2000; p.message(S.TIME);
    head.jumped = true;
    p.message(S2.INVENTORY2, { slots: { 36: wheat(64) } });
    head.jumped = false; head.now = 600_000;
    p.message(S.TIME); p.message(S.TIME);
    vi.advanceTimersByTime(1000);
    expect(shown(p)).toEqual(['Wheat', '9 min ago', '+1']);
  });

  it('in a recording that is paused right after a change it is listed, and no timer waits for the end of the pause', () => {
    const head = { now: 0, jumped: false, speed: 1 }, p = page('itemlog:1', { replay: { name: 'a', head } });
    p.message(S2.INVENTORY2, { clear: true, held: 0, slots: { 36: wheat(4) } });
    p.message(S.TIME);
    head.now = 1000; p.message(S2.INVENTORY2, { slots: { 36: wheat(5) } });
    head.speed = 0; p.message(S.REPLAY);
    vi.advanceTimersByTime(1000);
    expect([shown(p), vi.getTimerCount()]).toEqual([['Wheat', 'now', '+1'], 0]);
  });
});

describe('the trail', () => {
  it('has the way the bot went while the tab was hidden', () => {
    const p = page('trail:5'), lines = vi.fn(), at = (i: number) => ({ t: i * 50, x: i < 500 ? i * 0.2 : 100, y: 64, z: i < 500 ? 0 : (i - 500) * 0.2, yaw: 0, pitch: 0, headYaw: 0, flags: 1 });
    p.session.bot.push(at(0));
    p.picture();
    // messages and no pictures
    for (let i = 1; i < 1000; i++) { p.message(S.POSE); p.session.bot.push(at(i)); }
    vi.spyOn((p.extras as unknown as { lines: { draw: (...a: unknown[]) => void } }).lines, 'draw').mockImplementation((_f, set) => { lines((set as { count: number }).count, [...(set as { floats: Float32Array }).floats], (set as { origin: View }).origin); });
    p.picture(50_000);
    const [count, floats, origin] = lines.mock.calls.at(-1)! as [number, number[], View];
    // along one side and along the other, no short cut between them
    const ends = Array.from({ length: count }, (_, i) => [0, 3].map(k => [floats[i * 8 + k] + origin.x, floats[i * 8 + k + 2] + origin.z])).flat();
    expect(count).toBeGreaterThan(10);
    expect(ends.every(([x, z]) => Math.abs(z) < 0.3 || Math.abs(x - 100) < 0.3)).toBe(true);
    expect(Math.max(...ends.map(([, z]) => z))).toBeGreaterThan(95);
  });
});
