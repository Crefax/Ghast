/**
 * Text components as the server sends them (JSON) → runs of plain text with one style each: nested parts, translations
 * with arguments, section signs, colours. It becomes pixels (text.ts) or the text of a DOM node, never markup.
 *
 * The text comes from strangers on a server: the number of parts, the depth and the length are limited, and the limits
 * hold for the whole of a component (a translation may name an argument many times over, and arguments nest).
 */
import type { Text } from '../shared/protocol2.js';

/** How a piece of text looks. Shared between runs: never changed in place. */
export interface Style {
  /** 0xRRGGBB; null: the colour the line is drawn with. */
  color: number | null;
  bold: boolean; italic: boolean; underlined: boolean; strikethrough: boolean; obfuscated: boolean;
  /** 0xAARRGGBB of the shadow instead of a quarter of the text's colour. */
  shadow: number | null;
  /** Font id without `minecraft:`; null: the default font. */
  font: string | null;
}

/** A picture in the text, 8 pixels wide like a glyph (from 1.21.9 on). */
export type Inline =
  | { kind: 'sprite'; atlas: string; sprite: string }
  /** `skin`: a texture the server's profile names, or the player's name / id to look it up by. */
  | { kind: 'head'; name?: string; id?: string; texture?: string; hat: boolean };

export interface Run { text: string; style: Style; inline?: Inline }

/** The translations of the session's version, by key. */
export type Translate = (key: string) => string | undefined;

export const PLAIN: Style = {
  color: null, bold: false, italic: false, underlined: false, strikethrough: false, obfuscated: false, shadow: null, font: null,
};

/** The sixteen colours, in the order of their section sign codes 0..f. */
export const COLORS: ReadonlyArray<readonly [name: string, rgb: number]> = [
  ['black', 0x000000], ['dark_blue', 0x0000aa], ['dark_green', 0x00aa00], ['dark_aqua', 0x00aaaa],
  ['dark_red', 0xaa0000], ['dark_purple', 0xaa00aa], ['gold', 0xffaa00], ['gray', 0xaaaaaa],
  ['dark_gray', 0x555555], ['blue', 0x5555ff], ['green', 0x55ff55], ['aqua', 0x55ffff],
  ['red', 0xff5555], ['light_purple', 0xff55ff], ['yellow', 0xffff55], ['white', 0xffffff],
];
const BY_NAME = new Map(COLORS);

/** `red`, `#ff8800` → 0xRRGGBB; null: not a colour. */
export function colorOf(v: unknown): number | null {
  if (typeof v !== 'string') return null;
  if (/^#[0-9a-f]{1,6}$/i.test(v)) return parseInt(v.slice(1), 16);
  return BY_NAME.get(v) ?? null;
}

/** What one component may cost: parts looked at, characters kept, parts inside parts. */
const MAX_PARTS = 4096, MAX_DEPTH = 64;
export const MAX_CHARS = 8192;
/** A single string is not looked at further than this (codes that add no character count too). */
const MAX_STRING = 4 * MAX_CHARS;

const OBJECT_CHAR = '\ufffc';

/** Keys as the game names them where nothing else is bound. */
const KEYS = new Map(Object.entries({
  'key.jump': 'Space', 'key.sneak': 'Left Shift', 'key.sprint': 'Left Control', 'key.forward': 'W', 'key.left': 'A', 'key.back': 'S', 'key.right': 'D',
  'key.inventory': 'E', 'key.swapOffhand': 'F', 'key.swapHands': 'F', 'key.drop': 'Q', 'key.chat': 'T', 'key.command': '/', 'key.playerlist': 'Tab',
  'key.use': 'Right Button', 'key.attack': 'Left Button', 'key.pickItem': 'Middle Button', 'key.advancements': 'L', 'key.togglePerspective': 'F5',
  'key.quickActions': 'G', 'key.socialInteractions': 'P', 'key.screenshot': 'F2', 'key.fullscreen': 'F11',
}));

type Obj = Record<string, unknown>;
const isObject = (v: unknown): v is Obj => typeof v === 'object' && v !== null && !Array.isArray(v);

class Resolver {
  private parts = MAX_PARTS;
  readonly out: Run[] = [];

  constructor(private readonly lang: Translate, private chars: number) {}

  visit(t: unknown, style: Style, depth: number): void {
    if (this.parts-- <= 0 || this.chars <= 0 || depth > MAX_DEPTH) return;
    if (typeof t === 'string') this.literal(t, style);
    else if (typeof t === 'number' || typeof t === 'boolean') this.literal(String(t), style);
    else if (Array.isArray(t)) {
      // a list is its first part with the others as that part's children
      const own = this.rootStyle(t, style);
      for (let i = 0; i < t.length && this.parts > 0 && this.chars > 0; i++) this.visit(t[i], i ? own : style, depth + 1);
    } else if (isObject(t)) {
      // a value of a mixed NBT list is wrapped so
      if ('' in t && Object.keys(t).length === 1) { this.visit(t[''], style, depth + 1); return; }
      const own = styleOf(t, style);
      this.content(t, own, depth);
      if (Array.isArray(t.extra)) for (let i = 0; i < t.extra.length && this.parts > 0 && this.chars > 0; i++) this.visit(t.extra[i], own, depth + 1);
    }
  }

  private rootStyle(list: unknown[], style: Style): Style {
    let first: unknown = list[0];
    for (let i = 0; Array.isArray(first) && i < MAX_DEPTH; i++) first = first[0];
    return isObject(first) ? styleOf(first, style) : style;
  }

  private content(t: Obj, style: Style, depth: number): void {
    if (isText(t.text)) this.literal(String(t.text), style);
    else if (typeof t.translate === 'string') this.translation(t.translate, t, style, depth);
    else if (typeof t.keybind === 'string') this.literal(keyName(t.keybind, this.lang), style);
    else if (isObject(t.score)) { if (isText(t.score.value)) this.literal(String(t.score.value), style); }
    else if (typeof t.selector === 'string') this.literal(t.selector, style);
    else if (typeof t.sprite === 'string') {
      this.inline({ kind: 'sprite', atlas: bare(typeof t.atlas === 'string' ? t.atlas : 'blocks'), sprite: bare(t.sprite) }, style);
    } else if (t.player !== undefined) this.inline(headOf(t.player, t.hat), style);
  }

  private translation(key: string, t: Obj, style: Style, depth: number): void {
    const args = Array.isArray(t.with) ? t.with : [];
    const format = this.lang(key) ?? (typeof t.fallback === 'string' ? t.fallback : key);
    const pieces = decompose(format.slice(0, MAX_STRING), args.length);
    if (!pieces) { this.literal(format, style); return; }
    for (const p of pieces) {
      if (this.parts <= 0 || this.chars <= 0) return;
      if (typeof p === 'string') this.literal(p, style); else this.visit(args[p], style, depth + 1);
    }
  }

  private inline(inline: Inline, style: Style): void {
    this.chars--;
    this.out.push({ text: OBJECT_CHAR, style, inline });
  }

  /** Plain text with section signs: a colour ends the formats before it, `r` goes back to the part's own style. */
  private literal(s: string, base: Style): void {
    if (s.length > MAX_STRING) s = s.slice(0, MAX_STRING);
    let style = base, from = 0;
    for (let at = s.indexOf('\u00a7'); at >= 0; at = s.indexOf('\u00a7', from)) {
      this.push(s.slice(from, at), style);
      const code = s.charAt(at + 1).toLowerCase();
      from = at + 2;
      style = code === 'r' ? base : formatted(style, code);
      this.chars--; // (a code costs what a character does: nothing here is free)
      if (from >= s.length || this.chars <= 0) return;
    }
    this.push(from ? s.slice(from) : s, style);
  }

  private push(text: string, style: Style): void {
    if (!text || this.chars <= 0) return;
    if (text.length > this.chars) text = text.slice(0, this.chars);
    this.chars -= text.length;
    const last = this.out[this.out.length - 1];
    if (last && last.style === style && !last.inline) last.text += text; else this.out.push({ text, style });
  }
}

const isText = (v: unknown): boolean => typeof v === 'string' || typeof v === 'number' || typeof v === 'boolean';
/** A name without the game's own namespace. */
export const bare = (id: string): string => (id.startsWith('minecraft:') ? id.slice(10) : id);

function formatted(s: Style, code: string): Style {
  const color = code ? '0123456789abcdef'.indexOf(code) : -1;
  if (color >= 0) return { ...PLAIN, color: COLORS[color][1], shadow: s.shadow, font: s.font };
  switch (code) {
    case 'k': return { ...s, obfuscated: true };
    case 'l': return { ...s, bold: true };
    case 'm': return { ...s, strikethrough: true };
    case 'n': return { ...s, underlined: true };
    case 'o': return { ...s, italic: true };
    default: return s;
  }
}

const FLAGS = ['bold', 'italic', 'underlined', 'strikethrough', 'obfuscated'] as const;

function styleOf(t: Obj, parent: Style): Style {
  let s = parent;
  const change = (patch: Partial<Style>) => { s = s === parent ? { ...parent, ...patch } : Object.assign(s, patch); };
  if (t.color !== undefined) {
    const color = colorOf(t.color);
    if (color !== null) change({ color }); else if (t.color === 'reset') change({ color: null });
  }
  // (a flag comes as true, as a byte of NBT, or in old components as text)
  for (const k of FLAGS) if (t[k] !== undefined) change({ [k]: t[k] === true || t[k] === 1 || t[k] === 'true' });
  if (typeof t.font === 'string') change({ font: bare(t.font) });
  if (typeof t.shadow_color === 'number') change({ shadow: t.shadow_color >>> 0 });
  else if (Array.isArray(t.shadow_color) && t.shadow_color.length === 4) {
    const [r, g, b, a] = t.shadow_color.map(v => Math.max(0, Math.min(255, Math.floor(Number(v) * 255) || 0)));
    change({ shadow: ((a << 24) | (r << 16) | (g << 8) | b) >>> 0 });
  }
  return s;
}

/**
 * A translation's text cut at its arguments: strings and argument numbers. `%s` is the next argument, `%2$s` the second,
 * `%%` a percent sign. Null: not a format the game takes (it shows the text as it is).
 */
export function decompose(format: string, args: number): Array<string | number> | null {
  const out: Array<string | number> = [], re = /%(?:(\d{1,4})\$)?([A-Za-z%]|$)/g;
  let from = 0, next = 0, text = '';
  for (let m = re.exec(format); m; m = re.exec(format)) {
    text += format.slice(from, m.index);
    from = m.index + m[0].length;
    if (m[0] === '%%') { text += '%'; continue; }
    const at = m[1] ? Number(m[1]) - 1 : next++;
    // (the oldest texts have %d too)
    if ((m[2] !== 's' && m[2] !== 'd') || at < 0 || at >= args) return null;
    if (text) out.push(text);
    text = '';
    out.push(at);
  }
  text += format.slice(from);
  if (text) out.push(text);
  return out;
}

function keyName(key: string, lang: Translate): string {
  const slot = /^key\.hotbar\.(\d)$/.exec(key);
  return slot ? slot[1] : (KEYS.get(key) ?? lang(key) ?? key);
}

function headOf(player: unknown, hat: unknown): Inline {
  const shown = hat !== false && hat !== 0;
  if (typeof player === 'string') return { kind: 'head', name: player, hat: shown };
  if (!isObject(player)) return { kind: 'head', hat: shown };
  const texture = typeof player.texture === 'string' ? player.texture : undefined;
  return { kind: 'head', name: typeof player.name === 'string' ? player.name : undefined, id: typeof player.id === 'string' ? player.id : undefined, texture, hat: shown };
}

/** The runs of a component; `chars`: how many characters are kept at most. */
export function resolve(t: Text | undefined, lang: Translate, style: Style = PLAIN, chars = MAX_CHARS): Run[] {
  const r = new Resolver(lang, Math.min(chars, MAX_CHARS));
  if (t !== undefined && t !== null) r.visit(t, style, 0);
  return r.out;
}

/** The text without its looks, for DOM nodes (titles, the chat log). */
export function plainText(t: Text | undefined, lang: Translate, chars = MAX_CHARS): string {
  return resolve(t, lang, PLAIN, chars).map(r => (r.inline ? '' : r.text)).join('');
}
