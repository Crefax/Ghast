/// <reference lib="dom" />
/** Where the camera is (camera.ts), without a page: the modes and places, and the blocks in its way. */
import { beforeAll, describe, expect, it, vi } from 'vitest';
import { CameraControl, Lens, nearCorner, type View } from '../src/camera.js';
import { BoxFacts, WorldBox, fillBox } from '../src/world/box.js';
import { column, store, world } from './world/fixture.js';

const canvas = { addEventListener: () => undefined } as unknown as HTMLElement;
const bot: View = { x: 1000, y: 70, z: -500, yaw: 1, pitch: 0.2 };
const far: View = { x: 5, y: 90, z: 6, yaw: 2, pitch: -0.5 };

beforeAll(() => { vi.stubGlobal('window', { addEventListener: () => undefined }); });

describe('free camera', () => {
  /** Where the third person starts: behind the bot, not in its head. */
  const behind = (): View => new CameraControl(canvas, 'tp').update(0.016, bot);

  it('opened with ?mode=free it starts behind the bot, as soon as that is known', () => {
    const c = new CameraControl(canvas, 'free');
    c.update(0.016, { x: 0, y: 80, z: 0, yaw: 0, pitch: 0 }, false); // no pose yet
    expect(c.update(0.016, bot)).toEqual(behind());
    expect(c.update(0.016, { ...bot, x: 1003 })).toEqual(behind()); // and stays there while the bot walks on
    expect(Math.hypot(behind().x - bot.x, behind().y - bot.y, behind().z - bot.z)).toBeCloseTo(4);
    expect(behind().y).toBeGreaterThan(bot.y);
  });

  it('?cam= places it in every start mode', () => {
    for (const mode of ['fp', 'tp', 'free'] as const) {
      const c = new CameraControl(canvas, mode);
      c.place(far);
      expect(c.mode).toBe('free');
      expect(c.update(0.016, bot)).toEqual(far);
    }
  });

  it('switched to, it goes on from the view it is given; from the bot\'s eyes it steps back', () => {
    const c = new CameraControl(canvas, 'tp');
    c.setMode('free', far);
    expect(c.update(0.016, bot)).toEqual(far);
    const eyes = new CameraControl(canvas, 'fp');
    eyes.setMode('free', bot);
    expect(eyes.update(0.016, bot)).toEqual(behind());
    const early = new CameraControl(canvas, 'fp');
    early.setMode('free'); // before the bot is there
    early.update(0.016, far, false);
    expect(early.update(0.016, bot)).toEqual(behind());
  });
});

describe('third person', () => {
  it('starts behind the bot, also when the page was there before its first pose', () => {
    const c = new CameraControl(canvas, 'tp'), nowhere: View = { x: 0, y: 80, z: 0, yaw: 0, pitch: 0 };
    expect(c.update(0.016, nowhere, false)).toEqual(nowhere);
    expect(c.update(0.016, bot).yaw).toBe(bot.yaw);
  });
});

/** A camera whose keys and wheel the test holds. */
function held(mode: 'fp' | 'tp' | 'free') {
  const on: Record<string, (e: unknown) => void> = {}, target = { addEventListener: (type: string, f: (e: unknown) => void) => { on[type] = f; } };
  vi.stubGlobal('window', target);
  const c = new CameraControl(target as unknown as HTMLElement, mode);
  vi.stubGlobal('window', { addEventListener: () => undefined });
  return { c, key: (code: string, down = true, tag?: string, more: object = {}) => on[down ? 'keydown' : 'keyup']({ code, ...more, target: { matches: (s: string) => !!tag && s.includes(tag) } }), wheel: (deltaY: number) => on.wheel({ deltaY, preventDefault: () => undefined }) };
}

describe('what the extras add to the camera', () => {
  const run = (c: CameraControl, seconds: number, eye = bot): View => { let v = eye; for (let i = 0; i < seconds * 60; i++) v = c.update(1 / 60, eye); return v; };

  it('sits in another one\'s eyes, goes around it, and comes back when it is gone', () => {
    const c = new CameraControl(canvas, 'fp'), other: View = { x: 5, y: 65, z: 5, yaw: 2, pitch: 0.1 };
    let lost = 0, there: View | null = other;
    c.onLost = () => { lost++; };
    c.follow(() => there);
    expect(c.update(0.016, bot)).toEqual(other);
    expect(c.picture).toBe('free'); // no hand, no bobbing, and the bot is drawn
    c.setMode('tp');
    const v = c.update(0.016, bot);
    expect(Math.hypot(v.x - 5, v.y - 65, v.z - 5)).toBeCloseTo(4);
    expect(v.yaw).toBe(2);
    there = null;
    c.update(0.016, bot);
    expect([lost, c.subject, c.picture]).toEqual([1, null, 'tp']);
    expect(Math.hypot(v.x - bot.x, v.z - bot.z)).toBeGreaterThan(100);
    expect(c.update(0.016, bot).yaw).toBe(bot.yaw);
  });

  it('turns around the bot by itself', () => {
    const c = new CameraControl(canvas, 'tp');
    c.update(0, bot);
    c.turning = Math.PI / 10;
    expect(run(c, 5).yaw - bot.yaw).toBeCloseTo(Math.PI / 2, 5);
  });

  it('glides: it starts and stops softly and comes as far as the other one', () => {
    const { c, key, wheel } = held('free');
    c.place({ x: 0, y: 80, z: 0, yaw: 0, pitch: 0 });
    key('KeyW');
    const plain = -run(c, 1).z;
    expect(plain).toBeCloseTo(12, 5);
    c.setGlide(true);
    c.place({ x: 0, y: 80, z: 0, yaw: 0, pitch: 0 });
    const first = -c.update(1 / 60, bot).z;
    expect(first).toBeLessThan(0.05);
    const moved = -run(c, 1).z;
    expect(moved).toBeGreaterThan(5);
    expect(moved).toBeLessThan(plain);
    key('KeyW', false);
    const on = -run(c, 0.1).z;
    expect(on).toBeGreaterThan(moved); // it rolls on
    expect(-run(c, 5).z).toBeCloseTo(-run(c, 1).z, 2);
    let said = 0;
    c.onSpeed = (v) => { said = v; };
    wheel(-1); wheel(-1);
    expect(said).toBeCloseTo(12 * 1.25 ** 2);
    for (let i = 0; i < 50; i++) wheel(1);
    expect(said).toBe(0.5);
  });

  it('a lens enlarges by its power and gives the old picture back exactly', () => {
    const l = new Lens();
    expect(l.fov(1.2)).toBe(1.2);
    l.on = true;
    for (let i = 0; i < 120; i++) l.step(1 / 60);
    expect(Math.tan(l.fov(1.2) / 2)).toBeCloseTo(Math.tan(0.6) / 4, 10);
    l.on = false;
    for (let i = 0; i < 120; i++) l.step(1 / 60);
    expect(l.fov(1.2)).toBe(1.2);
    for (let i = 0; i < 40; i++) l.turn(-1);
    expect(l.power).toBe(40);
  });

  it('does not fly while somebody types', () => {
    const { c, key } = held('free');
    c.place(far);
    key('KeyW', true, 'select');
    expect(run(c, 1)).toEqual(far);
  });

  it('does not fly on after a shortcut of the browser', () => {
    const { c, key } = held('free'), way = (): number => { c.place(far); const v = run(c, 1); return Math.hypot(v.x - far.x, v.y - far.y, v.z - far.z); };
    // Cmd+S: macOS says nothing when the S is let go
    key('MetaLeft', true, undefined, { key: 'Meta', metaKey: true }); key('KeyS', true, undefined, { metaKey: true }); key('MetaLeft', false);
    expect(way()).toBe(0);
    // nor of a key that was held before
    key('KeyW'); key('MetaLeft', true, undefined, { key: 'Meta', metaKey: true }); key('MetaLeft', false);
    expect(way()).toBe(0);
    key('KeyS', true, undefined, { ctrlKey: true });
    expect(way()).toBe(0);
    // Shift with Ctrl is faster, in any order
    key('ControlLeft', true, undefined, { ctrlKey: true }); key('ShiftLeft', true, undefined, { ctrlKey: true, shiftKey: true }); key('KeyD', true, undefined, { ctrlKey: true, shiftKey: true });
    expect(way()).toBeGreaterThan(40);
  });
});

describe('third person among blocks', () => {
  const f = world(), { stone, short_grass: grass } = f.id;
  /** The camera looking along yaw 0 (to -z) and level at an eye at 8.5, 20.5, 8.5, with blocks around it. */
  const distance = (at: (x: number, y: number, z: number) => number, eye: View = { x: 8.5, y: 20.5, z: 8.5, yaw: 0, pitch: 0 }): number => {
    const s = store(f, 0, 3), box = new WorldBox(f.data.shapes), c = new CameraControl(canvas, 'tp');
    for (let cz = -1; cz <= 1; cz++) for (let cx = -1; cx <= 1; cx++) s.load(column(cx, cz, 0, 3, at));
    box.set(fillBox(s, new BoxFacts(s.states), eye.x, eye.y, eye.z));
    c.clear = (x, y, z, dx, dy, dz, reach) => box.cast(x, y, z, dx, dy, dz, reach, true)?.t ?? reach;
    const v = c.update(0.016, eye);
    return Math.hypot(v.x - eye.x, v.y - eye.y, v.z - eye.z);
  };

  it('stops in front of a wall, and does not mind plants', () => {
    expect(distance(() => 0)).toBeCloseTo(4);
    expect(distance((_x, _y, z) => (z >= 10 ? grass : 0))).toBeCloseTo(4);
    // it goes back along (0, sin .35, cos .35); the line that starts nearest to the wall at z 10 is 1.4 blocks before it
    expect(distance((_x, _y, z) => (z >= 10 ? stone : 0))).toBeCloseTo(1.4 / Math.cos(0.35), 5);
  });

  it('keeps away from an edge that would only cut into the corner of the picture', () => {
    // a pillar beside the line of sight: the middle of the picture passes it, the lines around the eye do not
    const pillar = (x: number, _y: number, z: number): number => (x === 9 && z === 10 ? stone : 0);
    expect(distance(pillar, { x: 8.85, y: 20.5, z: 8.5, yaw: 0, pitch: 0 })).toBeCloseTo(4);
    expect(distance(pillar, { x: 8.95, y: 20.5, z: 8.5, yaw: 0, pitch: 0 })).toBeCloseTo(1.4 / Math.cos(0.35), 5);
  });

  it('starts its lines further out where the corners of a wide picture are', () => {
    expect(nearCorner(0.05, 1.2, 16 / 9)).toBe(0.1);
    expect(nearCorner(0.05, 1.8, 3)).toBeGreaterThan(0.1);
  });
});
