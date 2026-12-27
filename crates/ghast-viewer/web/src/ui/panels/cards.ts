/**
 * Two panels the game does not have, for somebody who watches a bot; both are off until they are switched on. They look
 * like the lines of the game's debug screen, one GUI scale smaller than the rest.
 */
import { PLAIN, bare, type Run, type Style } from '../components.js';
import { Memo, below, type Box, type Panel, type View } from '../gui.js';
import { itemName } from '../itemname.js';
import { titleCase } from '../itemtext.js';
import type { Painter } from '../raster.js';
import { LINE } from '../text.js';

/** What the page knows of the bot besides the messages about it; asked for once per tick while a card is shown. */
export interface BotInfo {
  /** Its feet, in the world. */
  x: number; y: number; z: number;
  /** As the game counts them, degrees: yaw 0 south, 90 west; pitch 90 straight down. */
  yaw: number; pitch: number;
  /** Names: `minecraft:overworld`, `minecraft:plains`. */
  dimension?: string; biome?: string;
  /** At the feet: sky << 4 | block. */
  light?: number;
  /** The block it looks at; its registry name when that is known. */
  target?: { x: number; y: number; z: number; block?: string };
}

/** The wire's angles (radians, yaw 0 north and growing to the left, pitch up) as the game shows them. */
export function gameAngles(yaw: number, pitch: number): { yaw: number; pitch: number } {
  const y = (((Math.PI - yaw) * 180) / Math.PI) % 360;
  return { yaw: y > 180 ? y - 360 : y <= -180 ? y + 360 : y, pitch: (-pitch * 180) / Math.PI };
}

const FACING = [['south', '+Z'], ['west', '-X'], ['north', '-Z'], ['east', '+X']] as const;
export function facing(yaw: number): readonly [name: string, axis: string] { return FACING[Math.floor(yaw / 90 + 0.5) & 3]; }

/** A part of a row: text, or a sprite of 9 × 9. */
type Part = Run[] | { sprite: string; w: number };
type Row = Part[];

const GRAY: Style = { ...PLAIN, color: 0xb0b0b0 };
const say = (text: string, style: Style = PLAIN): Run[] => [{ text, style }];
const GAP = 3;

abstract class Card implements Panel {
  abstract readonly name: string;
  private readonly rows = new Memo<Array<{ parts: Row; width: number }>>();

  /** The rows, null: it is not shown. */
  protected abstract content(v: View): Row[] | null;
  /** What stands above it. */
  protected above(_v: View): number { return 0; }

  private get(v: View): Array<{ parts: Row; width: number }> | null {
    const rows = this.content(v);
    if (!rows?.length) return null;
    return this.rows.get(`${JSON.stringify(rows)},${v.fonts.version}`, () => rows.map(parts => ({ parts, width: parts.reduce((n, p) => n + (Array.isArray(p) ? v.fonts.width(p) : p.w) + GAP, -GAP) })));
  }

  /** GUI pixels per pixel of the card: whole screen pixels, one scale down. */
  private size(v: View): number { return v.scale > 1 ? (v.scale - 1) / v.scale : 1; }

  box(v: View): Box | null {
    const rows = this.get(v);
    if (!rows) return null;
    const k = this.size(v), w = Math.ceil((Math.max(...rows.map(r => r.width)) + 3) * k), h = Math.ceil(rows.length * LINE * k), y = 2 + this.above(v);
    return { x: 2, y: y + below(v, 2, y, w, h), w, h };
  }

  key(v: View): string { const rows = this.get(v); return rows ? JSON.stringify(rows) : ''; }

  draw(p: Painter, v: View): void {
    const b = this.box(v)!, q = p.at(b.x, b.y, this.size(v));
    this.get(v)!.forEach(({ parts, width }, i) => {
      const y = i * LINE;
      q.fill(0, y, width + 3, y + LINE, 0x90505050);
      let x = 2;
      for (const part of parts) {
        if (Array.isArray(part)) x = v.fonts.draw(q, part, x, y + 1, { color: 0xffe0e0e0, shadow: false }) + GAP;
        else { v.sprites.draw(q, part.sprite, x - 1, y); x += part.w + GAP; }
      }
    });
  }
}

/** Where the bot is, as the debug screen writes it. */
export class PositionCard extends Card {
  readonly name = 'position';

  protected content(v: View): Row[] | null {
    const i = v.info;
    if (!i || !v.switches.on('position')) return null;
    const [bx, by, bz] = [i.x, i.y, i.z].map(Math.floor), [name, axis] = facing(i.yaw), rest = (n: number) => n & 15;
    return [
      [say(`XYZ: ${i.x.toFixed(3)} / ${i.y.toFixed(5)} / ${i.z.toFixed(3)}`)],
      [say(`Block: ${bx} ${by} ${bz}`)],
      [say(`Chunk: ${bx >> 4} ${by >> 4} ${bz >> 4} `), say(`[${rest(bx)} ${rest(by)} ${rest(bz)}]`, GRAY)],
      [say(`Facing: ${name} (${axis}) (${i.yaw.toFixed(1)} / ${i.pitch.toFixed(1)})`)],
    ];
  }
}

/** The bot at a glance. */
export class InfoCard extends Card {
  readonly name = 'info';

  constructor(private readonly position: PositionCard) { super(); }

  protected override above(v: View): number { const b = this.position.box(v); return b ? b.y + b.h : 0; }

  protected content(v: View): Row[] | null {
    if (!v.switches.on('info')) return null;
    const { state, info: i } = v, s = state.status, rows: Row[] = [], n = (x: number) => String(Math.round(x * 10) / 10);
    const first: Row = [];
    if (s) {
      first.push({ sprite: 'hud/heart/full', w: 8 }, say(`${n(s.health)}/${n(s.maxHealth)}${s.absorption > 0 ? ` +${n(s.absorption)}` : ''}`));
      first.push({ sprite: 'hud/food_full', w: 8 }, say(`${s.food}`));
      if (s.armour > 0) first.push({ sprite: 'hud/armor_full', w: 8 }, say(`${s.armour}`));
    }
    const bars = this.bars(v);
    if (bars !== undefined) first.push({ sprite: bars ? `icon/ping_${Math.min(5, bars)}` : 'icon/ping_unknown', w: 10 });
    if (first.length) rows.push(first);
    const place = [i?.dimension && titleCase(i.dimension), i?.biome && (v.fonts.lang(`biome.minecraft.${bare(i.biome)}`) ?? titleCase(i.biome))].filter(p => !!p);
    if (place.length) rows.push([say(place.join(', '))]);
    if (i) rows.push([say(`Facing ${facing(i.yaw)[0]}`), ...(i.light === undefined ? [] : [say(`light ${Math.max(i.light >> 4, i.light & 15)}`), say(`(sky ${i.light >> 4}, block ${i.light & 15})`, GRAY)])]);
    const held = state.held;
    if (held) rows.push([[...itemName(v, held), ...((held.count ?? 1) > 1 ? say(` x${held.count}`) : [])], ...(held.max ? [say(`${held.max - (held.damage ?? 0)}/${held.max}`, GRAY)] : [])]);
    if (i?.target) {
      const t = i.target, block = t.block === undefined ? 'a block' : v.fonts.lang(`block.minecraft.${bare(t.block)}`) ?? titleCase(t.block);
      rows.push([say(`Looks at ${block}`), say(`${t.x} ${t.y} ${t.z}`, GRAY)]);
    }
    return rows;
  }

  /** The bot's own ping in the player list. */
  private bars(v: View): number | undefined {
    const all = v.state.tabList?.players;
    if (all) for (const p of Object.values(all)) if (p.name === v.account) return p.bars ?? 0;
    return undefined;
  }
}
