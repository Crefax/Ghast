/** The player list (Tab): columns, header and footer, faces, team colours, scores or hearts, ping. */
import type { TabPlayer } from '../../shared/protocol2.js';
import { PLAIN, type Run, type Style } from '../components.js';
import { Memo, below, countsAnew, type Box, type Panel, type View } from '../gui.js';
import type { Painter } from '../raster.js';
import { GAME_MODE } from '../state.js';
import { LINE, type Line } from '../text.js';
import { colorOf } from '../components.js';
import { animatedKey, playersShown } from './messages.js';
import { YELLOW, scoreRuns } from './sidebar.js';

const MOST = 80, ROWS = 20, GAP = 5, HEARTS_WIDTH = 90;

interface Entry { uuid: string; player: TabPlayer; name: Run[]; score: Run[]; scoreWidth: number; value: number; spectator: boolean }
interface Layout {
  entries: Entry[];
  header: Line[]; footer: Line[];
  columns: number; rows: number;
  nameWidth: number; scoreWidth: number; slot: number;
  faces: boolean; hearts: boolean;
  /** Of the background. */
  width: number; height: number;
}

/** A player's name as the lists show it: with the team's prefix, suffix and colour, unless the server gave it one of its own. */
export function shownName(v: Pick<View, 'state' | 'fonts'>, name: string, display: TabPlayer['display'], style: Style = PLAIN): Run[] {
  if (display !== undefined) return v.fonts.runs(display, style, 256);
  const team = v.state.teamOf(name), teams = v.state.teams?.teams, t = team !== undefined && teams && Object.hasOwn(teams, team) ? teams[team] : undefined;
  if (!t) return [{ text: name, style }];
  const color = colorOf(t.color), own = color === null ? style : { ...style, color };
  return [...v.fonts.runs(t.prefix, own, 256), { text: name, style: own }, ...v.fonts.runs(t.suffix, own, 256)];
}

/** The game's order: the server's own, spectators last, then by team and name. At most 80. */
export function sortPlayers(v: View): Array<[uuid: string, player: TabPlayer]> {
  const by = (a: string, b: string) => (a < b ? -1 : a > b ? 1 : 0), old = v.version < 13;
  return Object.entries(v.state.tabList?.players ?? {}).filter(([, p]) => !p.hidden).map(e => {
    const p = e[1];
    return { e, order: -(p.order ?? 0), spectator: p.mode === GAME_MODE.SPECTATOR ? 1 : 0, team: v.state.teamOf(p.name) ?? '', name: old ? p.name : p.name.toLowerCase() };
  }).sort((a, b) => a.order - b.order || a.spectator - b.spectator || by(a.team, b.team) || by(a.name, b.name)).slice(0, MOST).map(s => s.e);
}

/** A score shown as hearts blinks when it changes, and keeps the old value for a second. */
interface Health { last: number; shown: number; changed: number; until: number }

export class PlayerList implements Panel {
  readonly name = 'players';
  private readonly memo = new Memo<Layout>();
  private readonly healths = new Map<string, Health>();
  private lastTick = 0;

  tick(v: View): void {
    // (another session counts from 0 again, and a recording can go back)
    if (countsAnew(v.tick, this.lastTick)) this.healths.clear();
    this.lastTick = v.tick;
    if (!playersShown(v) || !v.state.scores?.listHearts) { this.healths.clear(); return; }
    for (const { uuid, value } of this.get(v).entries) {
      const h = this.healths.get(uuid);
      if (!h) { this.healths.set(uuid, { last: value, shown: value, changed: v.tick, until: 0 }); continue; }
      if (value !== h.last) { h.until = v.tick + (value < h.last ? 20 : 10); h.last = value; h.changed = v.tick; }
      if (v.tick - h.changed > 20) h.shown = value;
    }
  }

  private get(v: View): Layout {
    const { seen } = v.state;
    return this.memo.get(`${seen.tabList},${seen.teams},${seen.scores},${v.fonts.version},${v.w},${v.switches.version}`, () => this.layout(v));
  }

  private layout(v: View): Layout {
    const { state, fonts } = v, list = state.scores?.list, hearts = !!list && !!state.scores?.listHearts;
    const entries = sortPlayers(v).map(([uuid, player]): Entry => {
      const spectator = player.mode === GAME_MODE.SPECTATOR, value = list && Object.hasOwn(list, player.name) ? list[player.name] : undefined;
      const score = hearts ? [] : scoreRuns(v, value, YELLOW);
      return {
        uuid, player, spectator, name: shownName(v, player.name, player.display, spectator ? { ...PLAIN, italic: true } : PLAIN),
        score, scoreWidth: fonts.width(score), value: typeof value === 'number' ? value : Number(value) || 0,
      };
    });
    const nameWidth = Math.max(0, ...entries.map(e => fonts.width(e.name)));
    const widest = Math.max(0, ...entries.map(e => (e.scoreWidth ? fonts.width(' ') + e.scoreWidth : 0)));
    const scoreWidth = !list ? 0 : hearts ? HEARTS_WIDTH : widest;
    const faces = v.switches.on('heads') && entries.some(e => e.player.skin);
    let columns = 1;
    while (Math.ceil(entries.length / columns) > ROWS) columns++;
    const rows = Math.ceil(entries.length / columns), room = v.w - 50;
    const slot = Math.floor(Math.min(columns * ((faces ? 9 : 0) + nameWidth + scoreWidth + 13), room) / columns);
    const [header, footer] = [state.tabList?.header, state.tabList?.footer].map(t => fonts.layout(t, { maxWidth: room, maxLines: 40, chars: 4096 }));
    const width = Math.max(slot * columns + (columns - 1) * GAP, ...header.map(l => l.width), ...footer.map(l => l.width));
    const height = (header.length ? header.length * LINE + 1 : 0) + rows * LINE + (footer.length ? footer.length * LINE + 1 : 0);
    return { entries, header, footer, columns, rows, nameWidth, scoreWidth, slot, faces, hearts, width, height };
  }

  box(v: View): Box | null {
    if (!playersShown(v)) return null;
    const l = this.get(v), half = Math.floor(l.width / 2) + 1, x = Math.floor(v.w / 2) - half;
    // clear of the page's corners, as long as all of it stays on the screen
    const down = Math.max(0, Math.min(below(v, x, 9, half * 2, l.height + 1), v.h - 10 - l.height));
    return { x, y: 9 + down, w: half * 2, h: l.height + 1 };
  }

  key(v: View): string {
    if (!playersShown(v)) return '';
    const { seen } = v.state, l = this.get(v), lines = [...l.header, ...l.footer];
    let blink = '';
    if (l.hearts) for (const e of l.entries) { const h = this.healths.get(e.uuid); blink += h ? `${h.shown}${this.blinks(h, v.tick) ? '*' : ''},` : ''; }
    return `${seen.tabList},${seen.teams},${seen.scores},${v.skins}${animatedKey(lines, v)}${blink}`;
  }

  private blinks(h: Health, tick: number): boolean { return h.until > tick && (h.until - tick) % 6 >= 3; }

  draw(p: Painter, v: View): void {
    const l = this.get(v), { fonts } = v, box = this.box(v)!, cx = Math.floor(v.w / 2), x0 = box.x, x1 = box.x + box.w;
    let y = box.y + 1;
    const text = (lines: Line[]) => {
      p.fill(x0, y - 1, x1, y + lines.length * LINE, 0x80000000);
      for (const line of lines) { fonts.draw(p, line.runs, cx - Math.floor(line.width / 2), y); y += LINE; }
      y++;
    };
    if (l.header.length) text(l.header);
    p.fill(x0, y - 1, x1, y + l.rows * LINE, 0x80000000);
    const left = cx - Math.floor((l.slot * l.columns + (l.columns - 1) * GAP) / 2);
    l.entries.forEach((e, i) => this.entry(p, v, l, e, left + Math.floor(i / l.rows) * (l.slot + GAP), y + (i % l.rows) * LINE));
    y += l.rows * LINE + 1;
    if (l.footer.length) text(l.footer);
  }

  private entry(p: Painter, v: View, l: Layout, e: Entry, x: number, y: number): void {
    p.fill(x, y, x + l.slot, y + 8, 0x20ffffff);
    v.sprites.draw(p, e.player.bars ? `icon/ping_${Math.min(5, e.player.bars)}` : 'icon/ping_unknown', x + l.slot - 11, y);
    if (l.faces) {
      const skin = v.skin(e.player.skin, e.uuid);
      if (skin) {
        const k = skin.width / 64;
        p.blit(skin, 8 * k, 8 * k, 8 * k, 8 * k, x, y, 8, 8);
        if (!e.player.hatless) p.blit(skin, 40 * k, 8 * k, 8 * k, 8 * k, x, y, 8, 8);
      }
      x += 9;
    }
    v.fonts.draw(p, e.name, x, y, { color: e.spectator ? 0x90ffffff : 0xffffffff });
    const from = x + l.nameWidth + 1, to = from + l.scoreWidth;
    if (e.spectator || to - from <= 5) return;
    if (l.hearts) this.hearts(p, v, e, from, to, y); else v.fonts.draw(p, e.score, to - e.scoreWidth, y);
  }

  private hearts(p: Painter, v: View, e: Entry, from: number, to: number, y: number): void {
    const h = this.healths.get(e.uuid), shown = h?.shown ?? e.value, blink = !!h && this.blinks(h, v.tick), { value } = e;
    const full = Math.ceil(Math.max(value, shown) / 2), all = Math.floor(Math.max(value, shown, 20) / 2);
    if (full <= 0) return;
    const step = Math.floor(Math.min((to - from - 4) / all, 9));
    if (step <= 3) {
      // too many for pictures: a number from red to green
      const share = Math.max(0, Math.min(1, value / 20)), color = (0xff000000 | (Math.floor((1 - share) * 255) << 16) | (Math.floor(share * 255) << 8)) >>> 0;
      let text = `${(value / 2).toFixed(1)}hp`;
      if (to - v.fonts.width(text) < from) text = (value / 2).toFixed(1);
      v.fonts.draw(p, text, Math.floor((to + from - v.fonts.width(text)) / 2), y, { color });
      return;
    }
    const heart = (name: string, i: number) => v.sprites.draw(p, `hud/heart/${name}`, from + i * step, y);
    const empty = blink ? 'container_blinking' : 'container';
    for (let i = full; i < all; i++) heart(empty, i);
    for (let i = 0; i < full; i++) {
      const k = i * 2 + 1, gold = i >= 10;
      heart(empty, i);
      if (blink && k <= shown) heart(k < shown ? 'full_blinking' : 'half_blinking', i);
      if (k < value) heart(gold ? 'absorbing_full' : 'full', i); else if (k === value) heart(gold ? 'absorbing_half' : 'half', i);
    }
  }
}
