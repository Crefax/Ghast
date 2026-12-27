/** What the bot gains and loses (src/extras/itemlog.ts): messages in, lines and totals out. */
import { describe, expect, it } from 'vitest';
import { ItemLog } from '../src/extras/itemlog.js';
import { S2, type Item } from '../src/shared/protocol2.js';
import { PanelState } from '../src/ui/state.js';
import { feed, json, status, type Message } from './ui/messages.js';

const of = (id: string, count = 1, more: Partial<Item> = {}): Item => ({ id: `minecraft:${id}`, count, ...more });
const bag = (slots: Record<number, Item | null>, more: object = {}): Message => json(S2.INVENTORY2, { slots, ...more });
const whole = (slots: Record<number, Item>, more: object = {}): Message => bag(slots, { clear: true, held: 0, ...more });
const CHEST = { clear: true, id: 3, kind: 'minecraft:generic_9x3', title: 'Farm', size: 63 };
const box = (slots: Record<number, Item | null>, more: object = {}): Message => json(S2.WINDOW, { slots, ...more });
const closed = json(S2.WINDOW, null);

/** A bot whose messages come one by one, each after the log has looked, as on the page. */
function bot(...first: Message[]) {
  const panels = new PanelState(), log = new ItemLog(panels);
  const b = {
    panels, log, now: 0, away: false,
    /** So many ms later. */
    at(ms: number, ...messages: Message[]) { b.now += ms; for (const m of messages) { log.look(b.now, b.away); feed(panels, [m]); } return b; },
    /** Nothing happens for a while, and the page's timer looks. */
    rest(ms = 3000) { for (let t = 0; t < ms; t += 300) { b.now += 300; log.look(b.now, b.away); } return b; },
    /** `+16 wheat`, the newest first. */
    get lines() { return log.lines.map(l => `${l.n > 0 ? '+' : ''}${l.n} ${l.it ? l.it.id.slice(10) : `lost at death (${l.kinds})`}${l.box ? ` ${l.n > 0 ? 'from' : 'to'} ${String(l.box.title ?? '?')}` : ''}`); },
    get totals() { return Object.fromEntries([...log.totals.values()].map(t => [t.it.id.slice(10), [t.gained, -t.lost]])); },
  };
  return b.at(0, ...first).rest();
}

describe('items in and out', () => {
  it('begins with what is there, and counts what comes and goes', () => {
    const b = bot(whole({ 36: of('wheat', 20) }));
    expect([b.lines, b.totals]).toEqual([[], {}]);
    b.at(0, bag({ 36: of('wheat', 36), 37: of('stick') })).rest().at(0, bag({ 37: null })).rest();
    expect(b.lines).toEqual(['-1 stick', '+1 stick', '+16 wheat']);
    expect(b.totals).toEqual({ wheat: [16, -0], stick: [1, -1] });
  });

  it('a stack that is moved is nothing, also while it hangs on the pointer or is torn into messages', () => {
    const b = bot(whole({ 9: of('wheat', 64), 5: of('iron_helmet') }));
    b.at(0, bag({ 9: null }, { cursor: of('wheat', 64) })).rest();
    b.at(0, bag({ 40: of('wheat', 32) }, { cursor: of('wheat', 32) })).rest().at(0, bag({ 45: of('wheat', 32) }, { cursor: null })).rest();
    // out of a slot in one message and into another in the next
    b.at(0, bag({ 40: null })).at(50, bag({ 12: of('wheat', 32) })).rest();
    // helmet to the crafting grid; what could be crafted of it is not there yet
    b.at(0, bag({ 5: null, 1: of('iron_helmet'), 0: of('iron_nugget') })).rest();
    expect([b.lines, b.totals]).toEqual([[], {}]);
  });

  it('wear and the names of tools are nothing, colours and given names tell things apart', () => {
    const b = bot(whole({ 36: of('diamond_hoe', 1, { max: 1561 }), 37: of('wool', 4, { damage: 1 }), 38: of('paper', 2, { name: 'Ticket' }) }));
    b.at(0, bag({ 36: of('diamond_hoe', 1, { max: 1561, damage: 9, name: 'Hoe [9]' }) })).rest();
    expect(b.lines).toEqual([]);
    b.at(0, bag({ 37: of('wool', 4, { damage: 2 }), 38: of('paper', 2) })).rest();
    expect(b.lines).toHaveLength(4);
  });

  it('what goes on is one line, and what is taken back never was', () => {
    const b = bot(whole({ 36: of('wheat', 1) }));
    for (let i = 2; i <= 21; i++) b.at(400, bag({ 36: of('wheat', i) }));
    b.rest();
    expect(b.lines).toEqual(['+20 wheat']);
    // a block that the server did not take
    b.at(0, bag({ 37: of('stone', 5) })).rest().at(0, bag({ 37: of('stone', 4) })).at(600, bag({ 37: of('stone', 5) })).rest();
    expect([b.lines, b.totals.stone]).toEqual([['+5 stone', '+20 wheat'], [5, -0]]);
    // an hour of harvest is not one line
    for (let i = 0; i < 200; i++) b.at(1000, bag({ 38: of('carrot', i + 1) }));
    b.rest();
    expect(b.lines.filter(l => l.endsWith('carrot')).length).toBeGreaterThan(5);
    expect(b.totals.carrot).toEqual([200, -0]);
  });

  it('a sale right after a harvest does not eat the harvest', () => {
    const b = bot(whole({ 36: of('wheat', 60) }));
    b.at(0, bag({ 36: of('wheat', 64) })).at(500, bag({ 36: null })).rest();
    expect([b.lines, b.totals]).toEqual([['-64 wheat', '+4 wheat'], { wheat: [4, -64] }]);
  });

  it('says which container it went to and came from', () => {
    const b = bot(whole({ 36: of('wheat', 64), 37: of('bread', 3) }));
    b.at(0, box({}, CHEST)).at(50, box({ 0: of('wheat', 10), 5: of('bread', 9), 27: of('stick') })).rest();
    expect(b.lines).toEqual([]);
    b.at(0, bag({ 36: null }), box({ 0: of('wheat', 64), 1: of('wheat', 10) })).rest();
    b.at(0, bag({ 37: of('bread', 12) }), box({ 5: null })).rest();
    expect([b.lines, b.totals]).toEqual([['+9 bread from Farm', '-64 wheat to Farm'], { wheat: [0, -64], bread: [9, -0] }]);
    // closed before it has come to rest; and another one is opened at once
    b.at(0, bag({ 37: null }), box({ 5: of('bread', 12) })).at(50, closed).at(50, box({ 3: of('bread', 12) }, { ...CHEST, id: 4, title: 'Other' })).rest();
    expect(b.lines[0]).toBe('-12 bread to Farm');
    // something else that is used meanwhile is not said to be in it, nor what somebody else puts there
    b.at(0, bag({ 38: of('apple', 2) }), box({ 9: of('apple', 5) })).rest().at(0, box({ 10: of('dirt', 5) })).rest();
    expect(b.lines.slice(0, 2)).toEqual(['+2 apple', '-12 bread to Farm']);
  });

  it('into an empty chest right after it opened, and back out of it', () => {
    const b = bot(whole({ 36: of('wheat', 64) }));
    b.at(0, box({}, CHEST)).at(50, bag({ 36: null }), box({ 0: of('wheat', 64) })).at(400, bag({ 36: of('wheat', 64) }), box({ 0: null })).rest();
    expect([b.lines, b.totals]).toEqual([[], {}]);
    b.at(0, bag({ 36: null }), box({ 0: of('wheat', 64) })).rest();
    expect(b.lines).toEqual(['-64 wheat to Farm']);
  });

  it('crafting takes the one and gives the other', () => {
    const b = bot(whole({ 36: of('oak_planks', 8) }));
    b.at(0, bag({ 36: null, 1: of('oak_planks', 8) })).at(100, bag({ 0: of('crafting_table') })).at(100, bag({ 1: of('oak_planks', 4), 37: of('crafting_table') })).rest();
    expect(b.lines.sort()).toEqual(['+1 crafting_table', '-4 oak_planks']);
  });

  it('a death is one line, whenever the inventory is told to be empty', () => {
    const things = { 36: of('wheat', 64), 37: of('bread', 3), 5: of('iron_helmet') };
    // slot by slot before the news of the death
    const a = bot(status({ health: 20 }), whole(things));
    a.at(0, bag({ 36: null, 37: null })).at(50, bag({ 5: null }), status({ health: 0 })).rest(20_000).at(0, status({ health: 20 })).rest();
    expect([a.lines, a.totals.wheat, a.totals.iron_helmet]).toEqual([['-68 lost at death (3)'], [0, -64], [0, -1]]);
    // with the respawn, all anew
    const b = bot(status({ health: 20 }), whole(things));
    b.at(0, status({ health: 0 })).rest(5000).at(0, status({ health: 20 }), whole({})).at(200, bag({ 36: of('stone_sword') })).rest();
    expect(b.lines).toEqual(['-68 lost at death (3)', '+1 stone_sword']);
    // a world where one keeps everything
    const c = bot(status({ health: 20 }), whole(things));
    c.at(0, status({ health: 0 })).rest(5000).at(0, status({ health: 20 }), whole({})).at(200, bag(things)).rest();
    expect([c.lines, c.totals]).toEqual([[], {}]);
    c.at(0, bag({ 36: of('wheat', 65) })).rest();
    expect(c.lines).toEqual(['+1 wheat']);
    // kicked while dead
    const d = bot(status({ health: 20 }), whole(things));
    d.at(0, bag({ 36: null, 37: null, 5: null }), status({ health: 0 })).at(100);
    d.log.look(d.now);
    d.away = true;
    expect(d.rest().lines).toEqual(['-68 lost at death (3)']);
  });

  it('another connection, server or world: it goes on from what is there', () => {
    const b = bot(whole({ 36: of('wheat', 10) }));
    b.at(0, bag({ 36: of('wheat', 12) }));
    b.at(20); b.log.look(b.now); b.panels.reset(); // what was seen before still counts
    b.at(8000, whole({ 36: of('diamond', 64) })).rest();
    expect(b.lines).toEqual(['+2 wheat']);
    b.at(0, whole({ 36: of('emerald', 5) })).rest(); // the bot was sent to another server
    b.away = true;
    b.at(0, bag({ 36: null })).rest();
    b.away = false;
    b.rest().at(0, whole({ 40: of('stick', 5) })).rest();
    expect(b.lines).toEqual(['+2 wheat']);
    // the contents come a little after the inventory
    b.at(0, whole({})).at(300, bag({ 36: of('wheat', 64), 37: of('bread', 3) })).rest();
    expect(b.lines).toEqual(['+2 wheat']);
    // but an empty one that fills later has found something
    b.at(0, whole({})).rest().at(0, bag({ 36: of('wheat', 1) })).rest();
    expect(b.lines).toEqual(['+1 wheat', '+2 wheat']);
  });

  it('a jump in a recording is no change, forwards and back', () => {
    const b = bot(whole({ 36: of('wheat', 10) }));
    b.at(0, bag({ 36: of('wheat', 11) })); // not at rest yet
    b.away = true;
    b.at(10, bag({ 36: of('wheat', 500), 37: of('diamond', 9) }));
    b.now = 600_000;
    b.away = false;
    b.rest().at(0, bag({ 37: of('diamond', 10) })).rest();
    expect(b.lines).toEqual(['+1 diamond', '+1 wheat']);
    b.away = true;
    b.at(0, whole({ 36: of('wheat', 3) }));
    b.now = 5000;
    b.away = false;
    b.rest().at(0, bag({ 36: of('wheat', 4) })).rest();
    expect([b.lines[0], b.totals]).toEqual(['+1 wheat', { diamond: [1, -0], wheat: [2, -0] }]);
  });

  it('knows for how long it has watched, and begins again when asked', () => {
    const b = bot(whole({ 36: of('wheat', 10) })), start = b.now;
    b.rest(60_000);
    expect(b.now - b.log.watched(b.now)).toBeLessThanOrEqual(300);
    expect(b.log.watched(b.now + 3_600_000) - b.log.watched(b.now)).toBeLessThan(6000); // nobody said anything
    b.away = true;
    b.rest(30_000);
    const before = b.log.watched(b.now);
    b.away = false;
    b.rest(30_000);
    expect([before <= start + 60_300, b.log.watched(b.now) - before > 29_000]).toEqual([true, true]);
    b.at(0, bag({ 36: of('wheat', 11) })).rest();
    b.log.again(b.now);
    expect([b.lines, b.totals, b.log.watched(b.now)]).toEqual([[], {}, 0]);
    b.at(0, bag({ 36: of('wheat', 13) })).rest();
    expect(b.totals).toEqual({ wheat: [2, -0] });
  });

  it('never keeps more than it shows, whatever a server calls its things', () => {
    const b = bot(whole({}));
    b.rest();
    for (let i = 0; i < 2000; i++) b.at(3000, bag({ 36: of('paper', 1, { name: `Ticket ${i}` }) }));
    expect([b.log.lines.length, b.log.totals.size]).toEqual([50, 400]);
  });

  it('a recording that stands still: what has changed is counted, and nobody waits for more', () => {
    const b = bot(whole({ 36: of('wheat', 10) }));
    b.at(0, bag({ 36: null }));
    expect([b.log.look(b.now, false, true), b.lines]).toEqual([false, ['-10 wheat']]);
    // in the middle of a move: the other half comes when it goes on
    b.at(50, bag({ 37: of('wheat', 10) })).rest();
    expect([b.lines, b.totals]).toEqual([[], {}]);
    // what a respawn gives back is no gain
    b.at(0, status({ health: 0 }), bag({ 37: null })).at(1000, status({ health: 20 }));
    b.log.look(b.now);
    expect(b.log.look(b.now, false, true)).toBe(false);
    b.at(100, bag({ 37: of('wheat', 10) })).rest();
    expect(b.lines).toEqual([]);
  });

  it('a stack of nothing is no stack', () => {
    const b = bot(whole({ 36: of('wheat', 10) }));
    b.at(0, bag({ 37: of('bread', 0) }));
    expect([b.log.look(b.now), b.lines]).toEqual([false, []]);
  });

  it('asks to be called again only while something is not at rest', () => {
    const b = bot(whole({ 36: of('wheat', 10) }));
    expect(b.log.look(b.now)).toBe(false);
    b.at(0, bag({ 36: of('wheat', 11) }));
    expect(b.log.look(b.now)).toBe(true);
    expect(b.log.look(b.now + 300)).toBe(false);
    expect(b.lines).toEqual(['+1 wheat']);
  });
});
