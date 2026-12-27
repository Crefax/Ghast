/** The options as one list (ui/choices.ts): kept values, the URL on top, presets, links; and the quality options at work. */
import { describe, expect, it } from 'vitest';
import { OWN, PRESETS, Settings, readSet, withoutChoices, type Choice, type Store } from '../../src/ui/choices.js';
import { LOOKS, LookOptions } from '../../src/ui/look-options.js';
import { joinLists } from '../../src/ui/options.js';
import { Pacer, Quality } from '../../src/ui/quality.js';
import { SWITCHES, Switches } from '../../src/ui/switches.js';

const memory = (): Store & { kept: Map<string, string> } => { const kept = new Map<string, string>(); return { kept, get: k => kept.get(k) ?? null, set: (k, v) => { kept.set(k, v); } }; };

/** As the page puts them together. */
function page(query = '', store: Store = memory(), small = false) {
  const q = new URLSearchParams(query), settings = new Settings(store, q, small), look = new LookOptions(store, q, small), switches = new Switches(store, q);
  let measured = 0;
  joinLists(settings, look, { switches, changed: () => { measured++; } });
  return { settings, look, switches, store, measured: () => measured, all: () => Object.fromEntries([...settings.entries.keys()].map(id => [id, settings.value(id)])) };
}

describe('the lists', () => {
  const all: Choice[] = [...OWN, ...LOOKS, ...SWITCHES];
  it('have one name for one thing, and first values that can be chosen', () => {
    expect(new Set(all.map(c => c.id)).size).toBe(all.length);
    for (const c of all) for (const v of [c.initial, c.small ?? c.initial]) expect(c.choices ? c.choices.some(([n]) => n === v) : v === 0 || v === 1, c.id).toBe(true);
  });
  it('know every option of the presets, with values that can be chosen', () => {
    for (const p of Object.values(PRESETS)) for (const [id, v] of Object.entries(p)) {
      const c = all.find(o => o.id === id);
      expect(c?.choices ? c.choices.some(([n]) => n === v) : v === 0 || v === 1, id).toBe(true);
    }
  });
});

describe('presets', () => {
  it('a computer begins with Fancy, a phone with Fast', () => {
    expect(page().settings.preset()).toBe('fancy');
    expect(page('', undefined, true).settings.preset()).toBe('fast');
  });
  it('one changed option of them makes it a choice of one\'s own, another one does not', () => {
    const { settings } = page();
    settings.set('chat', 0);
    expect(settings.preset()).toBe('fancy');
    settings.set('clouds', 0);
    expect(settings.preset()).toBe(null);
    settings.use('best');
    expect([settings.preset(), settings.value('clouds'), settings.value('blend'), settings.value('chat')]).toEqual(['best', 2, 5, 0]);
  });
});

describe('what is chosen', () => {
  it('is kept by the browser, in the store of its own list', () => {
    const store = memory(), first = page('', store);
    first.settings.set('smooth', 0); first.settings.set('fov', 90); first.settings.set('sidebar', 0);
    expect(first.measured()).toBe(1); // only the panels are laid out again
    const again = page('', store);
    expect([again.settings.on('smooth'), again.look.value('fov'), again.switches.on('sidebar')]).toEqual([false, 90, false]);
    expect([...store.kept.keys()].sort()).toEqual(['viewer-hud', 'viewer-look', 'viewer-options']);
  });
  it('tells who watches, once per change', () => {
    const { settings } = page(), seen: string[] = [];
    settings.watch(id => seen.push(id));
    settings.set('fog', 0); settings.set('fog', 0); settings.set('fog', 7); settings.set('nothing', 1);
    expect(seen).toContain('fog');
    expect(settings.on('fog')).toBe(false);
  });
  it('does not mind what somebody else left in the store', () => {
    const store = memory();
    store.set('viewer-options', '{"smooth":"x","view":7,"blend":3,"toString":1}');
    expect(page('', store).settings.preset()).toBe(null);
    expect([page('', store).settings.value('view'), page('', store).settings.value('blend')]).toEqual([0, 3]);
    store.set('viewer-options', '[1');
    expect(page('', store).settings.preset()).toBe('fancy');
  });
  it('goes back to the beginning', () => {
    for (const small of [false, true]) {
      const p = page('set=base:best,chat:0&look=fov:33', undefined, small), fresh = page('', undefined, small);
      p.settings.set('view', 4);
      p.settings.reset();
      expect(p.all()).toEqual(fresh.all());
    }
  });
});

describe('the URL', () => {
  it('holds until an option is touched', () => {
    const store = memory(), p = page('set=clouds:0,chat:0,smooth:0,attack:2,scale:3,nonsense:4,view:5', store);
    expect([p.look.value('clouds'), p.switches.on('chat'), p.settings.on('smooth'), p.switches.value('attack'), p.switches.value('scale'), p.settings.value('view')]).toEqual([0, false, false, 2, 3, 0]);
    expect(store.get('viewer-options')).toBe(null); // nothing of it is kept
    p.settings.set('smooth', 1);
    expect(p.settings.on('smooth')).toBe(true);
  });
  it('with a preset forgets what this browser has kept', () => {
    const store = memory();
    page('', store).settings.set('fov', 110);
    page('', store).settings.set('fog', 0);
    const p = page('set=base:fast,fps:30', store, false);
    expect([p.settings.value('view'), p.settings.value('fps'), p.look.value('fov'), p.settings.on('fog')]).toEqual([6, 30, 70, true]);
    expect(readSet('base:nothing,a:,b:x,c:-1')).toEqual({ base: null, values: new Map([['c', -1]]) });
  });
  it('knows the parameters from before', () => {
    const { settings } = page('fx=0&aa=0&scale=0.33');
    expect([settings.value('particles'), settings.on('antialias'), settings.value('resolution'), settings.on('adapt')]).toEqual([0, false, 33, false]);
    expect(page('fx=9&scale=7').settings.value('resolution')).toBe(100);
  });
  it('a link gives the same page in every browser', () => {
    const p = page('mode=tp&token=t&hide=chat&look=brightness:0.3&gui=2');
    p.settings.use('best'); p.settings.set('fov', 60); p.settings.set('fps', 30);
    const link = p.settings.link(), other = memory();
    page('', other).settings.set('tilt', 0);
    expect([link.get('mode'), link.get('token'), link.get('hide'), link.get('look')]).toEqual(['tp', 't', null, null]);
    for (const small of [false, true]) expect(page(String(link), other, small).all()).toEqual(p.all());
    expect(String(withoutChoices(link))).toBe('mode=tp&token=t');
    expect(page().settings.link().get('set')).toBe('base:fancy');
    expect(page('', undefined, true).settings.link().get('set')).toBe('base:fast');
  });
});

describe('quality', () => {
  function parts() {
    const told: unknown[] = [];
    return {
      told, scene: { visibility: { farthest: Infinity }, choose: (w: object, m: boolean) => { told.push([w, m]); } },
      particles: { level: 2 as number, clear: () => { told.push('clear'); } }, look: { farthest: 0, fog: true }, entities: { range: 1, shadows: true },
    };
  }
  it('tells the worker only what changed: it makes all meshes again', () => {
    const { settings } = page(), p = parts();
    new Quality(settings, p);
    expect(p.told).toEqual([[{}, true]]);
    settings.set('leaves', 0); settings.set('mipmaps', 0); settings.set('blend', 5); settings.set('blend', -1); settings.set('chat', 0);
    expect(p.told.slice(1)).toEqual([[{ fancyLeaves: false }, true], [{}, false], [{ blend: 5 }, false], [{ blend: undefined }, false], [{}, false]]);
    settings.set('view', 4);
    expect(p.look.farthest).toBe(64);
    settings.set('view', 0);
    expect(p.look.farthest).toBe(Infinity);
    settings.set('particles', 0);
    expect(p.told).toContain('clear');
  });
  it('lowers things by itself, says so, and stops when it may not', () => {
    const { settings } = page(), p = parts(), q = new Quality(settings, p);
    expect(q.lowered).toBe('');
    let now = 1000;
    const run = (seconds: number, cost: number): void => { for (const end = now + seconds * 1000; now < end; now += 50) q.step(now, cost, 5, true); };
    run(20, 90);
    expect(q.scale).toBe(0.5);
    expect(p.particles.level).toBeLessThan(2);
    expect(q.lowered).toBe('This device is too slow for all of it: the page has lowered the resolution to 50 % and the number of particles.');
    settings.set('resolution', 50);
    expect(q.scale).toBe(0.25);
    run(60, 1);
    expect([q.scale, p.particles.level, q.lowered]).toEqual([0.5, 2, '']);
    run(20, 90);
    settings.set('adapt', 0);
    expect([q.scale, p.particles.level, q.lowered]).toEqual([0.5, 2, '']);
    run(20, 90);
    expect(q.scale).toBe(0.5);
  });
  it('the frame limit takes every second picture of a display of 60', () => {
    const count = (hz: number, limit: number): number => { const p = new Pacer(); let n = 0; for (let i = 0; i < hz * 10; i++) if (p.due(1000 + (i * 1000) / hz + (i % 3) * 0.3, limit)) n++; return n / 10; };
    expect(count(60, 0)).toBe(60);
    expect(count(60, 30)).toBeCloseTo(30, 0);
    expect(count(144, 60)).toBeGreaterThan(55);
    expect(count(144, 60)).toBeLessThanOrEqual(61);
    expect(count(60, 60)).toBeGreaterThan(58);
  });
});
