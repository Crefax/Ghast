/** What one picture takes from the session (render/frame.ts): the bot's state goes on in ticks, whatever the frame rate. */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { CameraControl } from '../src/camera.js';
import { PictureClock } from '../src/clock.js';
import { FrameBuilder, type Frame } from '../src/render/frame.js';
import { Look } from '../src/render/look.js';
import { Session, type SessionSink } from '../src/session.js';
import { EVENT, POSE, S, SELF, Writer, messages } from '../src/shared/protocol.js';
import { S2 } from '../src/shared/protocol2.js';
import { LookOptions } from '../src/ui/look-options.js';

let now: number, session: Session, builder: FrameBuilder;
const nothing = (): void => undefined;

function tell(...list: Array<[type: number, body: (w: Writer) => void]>): void {
  const w = new Writer();
  for (const [type, body] of list) { const at = w.begin(type); body(w); w.end(at); }
  for (const [type, r] of messages(w.done())) session.handle(type, r, now);
}
const json = (type: number, v: unknown): [number, (w: Writer) => void] => [type, (w) => { w.bytes(new TextEncoder().encode(JSON.stringify(v))); }];
const pose = (tick: number, flags: number): [number, (w: Writer) => void] => [S.POSE, (w) => { w.f64(now).u32(tick).f64(0).f64(64).f64(0).f32(0).f32(0).u8(POSE.GROUND | flags).f32(0).f32(0).f32(0); }];
/** Some seconds of a session: a pose per tick, three pictures per tick. The last picture. */
function run(ticks: number, flags = 0): Frame {
  let f: Frame | null = null;
  for (let i = 0; i < ticks; i++) { tell(pose(i, flags)); for (let k = 0; k < 3; k++) { now += 50 / 3; f = builder.build(now, now, 160, 90, 0); } }
  return f!;
}

beforeEach(() => {
  now = 1_000_000;
  vi.spyOn(performance, 'now').mockImplementation(() => now);
  const sink: SessionSink = { assets: nothing, world: nothing, world1: nothing, hasWorld: () => true, reset: nothing, alive: nothing, particles: nothing, explosion: nothing, lightning: nothing, replay: nothing };
  session = new Session(new PictureClock((at = now) => at), sink);
  const look = new Look(session, new LookOptions({ get: () => null, set: nothing }, new URLSearchParams()), () => null, () => null, { get: () => undefined });
  const camera = { picture: 'fp', around: 0, update: (_dt: number, eye: object) => ({ ...eye }), lens: { fov: (v: number) => v } };
  builder = new FrameBuilder(session, camera as unknown as CameraControl, look);
  tell(json(S.HELLO, { protocol: 2, account: 'Bot', viewDistance: 8, game: '26.4.1' }), json(S.STATE, { inGame: true, account: 'Bot', game: '26.4.1' }));
});
afterEach(() => { vi.restoreAllMocks(); });

describe('the frame', () => {
  it('sees narrower while a bow is drawn', () => {
    const plain = run(30).fov;
    tell(json(S2.INVENTORY2, { clear: true, held: 0, slots: { 36: { id: 'minecraft:bow' } } }));
    expect(run(10).fov).toBeCloseTo(plain, 5); // only held
    expect(run(40, POSE.USE).fov).toBeLessThan(plain * 0.9);
    expect(run(30).fov).toBeCloseTo(plain, 3);
    tell(json(S2.INVENTORY2, { clear: true, held: 0, slots: {} }));
    expect(run(40, POSE.USE).fov).toBeCloseTo(plain, 3); // an empty hand draws nothing
  });

  it('an old recording names the bow by its number', () => {
    tell(json(S.HELLO, { protocol: 1, account: 'Bot', viewDistance: 8 }), json(S.STATE, { inGame: true, account: 'Bot' }));
    const plain = run(30).fov;
    tell([S.INVENTORY, (w) => { w.u8(0); for (let i = 0; i < 9; i++) w.u16(i ? 0 : 261).u16(0).u8(1); }]);
    expect(run(40, POSE.USE).fov).toBeLessThan(plain * 0.9);
  });

  it('counts the ticks since the bot died, up to the end of its fall', () => {
    run(5);
    expect(session.self.death).toBe(0);
    tell([S.EVENTS, (w) => { w.u16(1).u32(SELF).u8(EVENT.DEATH); }]);
    run(10);
    expect(session.self.death).toBeGreaterThan(8);
    expect(session.self.death).toBeLessThan(13);
    run(30);
    expect(session.self.death).toBe(20);
  });
});
