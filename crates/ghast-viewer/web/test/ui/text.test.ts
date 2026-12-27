/** Components → runs (components.ts), glyphs and lines (font.ts, text.ts), pixels (raster.ts), with small fonts made here. */
import { describe, expect, it } from 'vitest';
import type { Text } from '../../src/shared/protocol2.js';
import { MAX_CHARS, decompose, plainText, resolve } from '../../src/ui/components.js';
import { browserGlyphs, type Fallback, type GlyphCanvas, type UnicodeSource } from '../../src/ui/font.js';
import { Painter, bitmap, over, pixels, type Bitmap } from '../../src/ui/raster.js';
import { Fonts } from '../../src/ui/text.js';
import { blockFont } from './fixture.js';

const words: Record<string, string> = {
  'chat.type.text': '<%s> %s', 'order': '%2$s before %1$s', 'percent': '%d%% of %s', 'bad': '%s and %s', 'twice': '%1$s%1$s',
};
const lang = (k: string): string | undefined => (Object.hasOwn(words, k) ? words[k] : undefined);
const runs = (t: Text) => resolve(t, lang).map(r => [r.text, ...Object.entries(r.style).filter(([, v]) => v !== null && v !== false).flat()]);

describe('components', () => {
  it('parts take the style of what they are in', () => {
    expect(runs({ text: 'a', color: 'red', bold: true, extra: ['b', { text: 'c', bold: false }, { text: 'd', color: '#ff8800' }] })).toEqual([
      ['ab', 'color', 0xff5555, 'bold', true], ['c', 'color', 0xff5555], ['d', 'color', 0xff8800, 'bold', true],
    ]);
    // a list: the first part is the parent of the others
    expect(runs([{ text: 'a', italic: true }, 'b'])).toEqual([['a', 'italic', true], ['b', 'italic', true]]);
    expect(runs(['', { text: 'x', color: 'gold' }, 'y'])).toEqual([['x', 'color', 0xffaa00], ['y']]);
  });

  it('section signs: a colour ends the formats, r goes back to the part\'s own style', () => {
    expect(runs('a\u00a7lb\u00a7cc\u00a7rd')).toEqual([['a'], ['b', 'bold', true], ['c', 'color', 0xff5555], ['d']]);
    expect(runs({ text: 'a\u00a7Bb\u00a7rc', color: 'green' })).toEqual([['a', 'color', 0x55ff55], ['b', 'color', 0x55ffff], ['c', 'color', 0x55ff55]]);
    // unknown codes and a sign at the end leave nothing
    expect(runs('a\u00a7zb\u00a7')).toEqual([['ab']]);
    // the codes of one part do not reach the next one
    expect(runs({ text: '\u00a7ca', extra: ['b'] })).toEqual([['a', 'color', 0xff5555], ['b']]);
  });

  it('NBT forms: flags as bytes, a wrapped value of a mixed list, colours as numbers', () => {
    expect(runs({ text: '', extra: [{ '': 'a' }, { text: 'b', bold: 1, italic: 0, shadow_color: -1 }] })).toEqual([['a'], ['b', 'bold', true, 'shadow', 0xffffffff]]);
    expect(runs({ text: 'a', shadow_color: [1, 0, 0, 0.5] })).toEqual([['a', 'shadow', 0x7fff0000]]);
  });

  it('translations: arguments in their own style, by number, a percent sign', () => {
    expect(runs({ translate: 'chat.type.text', with: [{ text: 'Bot', color: 'red' }, 'hi'] })).toEqual([['<'], ['Bot', 'color', 0xff5555], ['> hi']]);
    expect(plainText({ translate: 'order', with: ['a', 'b'] }, lang)).toBe('b before a');
    expect(plainText({ translate: 'percent', with: [5, 'it'] }, lang)).toBe('5% of it');
    expect(plainText({ translate: 'none', fallback: 'else %s', with: [1] }, lang)).toBe('else 1');
    expect(plainText({ translate: 'none' }, lang)).toBe('none');
    // too few arguments: the text as it is, like the game
    expect(plainText({ translate: 'bad', with: ['a'] }, lang)).toBe('%s and %s');
    expect(plainText({ translate: 'constructor' }, lang)).toBe('constructor');
    expect(decompose('100%', 1)).toBeNull();
  });

  it('keys, scores, selectors, pictures', () => {
    expect(plainText({ keybind: 'key.jump' }, lang)).toBe('Space');
    expect(plainText({ keybind: 'constructor' }, lang)).toBe('constructor');
    expect(plainText({ score: { name: 'a', objective: 'b', value: '7' } }, lang)).toBe('7');
    expect(plainText({ selector: '@a' }, lang)).toBe('@a');
    expect(resolve({ sprite: 'minecraft:block/stone' }, lang)[0].inline).toEqual({ kind: 'sprite', atlas: 'blocks', sprite: 'block/stone' });
    expect(resolve({ player: 'Bot', hat: false }, lang)[0].inline).toEqual({ kind: 'head', name: 'Bot', hat: false });
  });

  it('holds its limits, whatever is sent', () => {
    let deep: Text = 'x';
    for (let i = 0; i < 5000; i++) deep = { text: 'a', extra: [deep] };
    expect(plainText(deep, lang).length).toBeLessThan(100);
    // every level names its argument twice: 2^60 parts without a limit
    let wide: Text = 'x';
    for (let i = 0; i < 60; i++) wide = { translate: 'twice', with: [wide] };
    const start = performance.now();
    expect(plainText(wide, lang).length).toBeLessThanOrEqual(MAX_CHARS);
    expect(plainText('y'.repeat(5e6), lang)).toHaveLength(MAX_CHARS);
    expect(plainText({ translate: 'twice', with: ['\u00a7a'.repeat(1e6)] }, lang)).toBe('');
    expect(plainText(Array.from({ length: 1e6 }, () => 'z'), lang).length).toBeLessThanOrEqual(MAX_CHARS);
    expect(performance.now() - start).toBeLessThan(1000);
    for (const odd of [null, undefined, {}, [], [[]], { extra: 5 }, { with: 'x', translate: 'bad' }, { text: null }, { color: {}, text: 'a', shadow_color: [1] }]) {
      expect(() => resolve(odd as Text, lang)).not.toThrow();
    }
  });
});

const fonts = (fallback?: Fallback, unicode?: UnicodeSource): Fonts => {
  const f = new Fonts();
  f.set(new Map([['default', blockFont({ a: 5, b: 5, i: 1, l: 2, '.': 1 }, unicode, fallback)]]), lang);
  return f;
};
/** The picture as rows of characters, one per pixel, by what `name` calls the colours (0xAARRGGBB). */
function rows(b: Bitmap, name: Record<number, string>): string[] {
  const px = pixels(b), out: string[] = [];
  for (let y = 0; y < b.height; y++) {
    let row = '';
    for (let x = 0; x < b.width; x++) {
      const c = px[y * b.width + x], argb = ((c & 0xff00ff00) | ((c & 0xff) << 16) | ((c >>> 16) & 0xff)) >>> 0;
      row += c >>> 24 ? (name[argb] ?? '?') : '.';
    }
    out.push(row);
  }
  return out;
}

describe('lines', () => {
  it('a character is as wide as its picture and one more; bold one more', () => {
    const f = fonts();
    expect([f.width('a'), f.width('i'), f.width('l'), f.width('a i')]).toEqual([6, 2, 3, 12]);
    expect(f.width(f.runs({ text: 'ai', bold: true }))).toBe(10);
  });

  it('break at the last space, in a long word, and at line feeds', () => {
    const f = fonts(), text = (t: string, w?: number) => f.layout(t, { maxWidth: w }).map(l => l.runs.map(r => r.text).join(''));
    expect(text('aa bb ab', 28)).toEqual(['aa bb', 'ab']);
    expect(text('aaaaaaa', 20)).toEqual(['aaa', 'aaa', 'a']);
    expect(text('a\n\nb\n')).toEqual(['a', '', 'b', '']);
    expect(text('aa ', 12)).toEqual(['aa']);
    expect(text('')).toEqual([]);
    expect(text('aaa', 1)).toEqual(['a', 'a', 'a']);
    expect(f.layout('aa aa\nb', { maxWidth: 14 }).map(l => l.wrapped)).toEqual([false, true, false]);
    expect(f.layout('a\n'.repeat(1000), { maxLines: 7 })).toHaveLength(7);
    // the styles stay with their characters
    expect(f.layout({ text: 'aa ', color: 'red', extra: [{ text: 'bb', color: 'blue' }] }, { maxWidth: 13 }).map(l => l.runs.map(r => [r.text, r.style.color]))).toEqual([[['aa', 0xff5555]], [['bb', 0x5555ff]]]);
  });

  it('a text that does not fit ends with dots', () => {
    const f = fonts();
    expect(f.fit(f.runs('aaaaaa'), 25).map(r => r.text).join('')).toBe('aaa...');
    expect(f.fit(f.runs('aaa'), 25).map(r => r.text).join('')).toBe('aaa');
  });
});

describe('pixels of text', () => {
  const names = { 0xffffffff: '#', 0xff3f3f3f: 's', 0xffff5555: 'r', 0xff3f1515: 'd', 0xff000000: 'k' };
  const paint = (t: Text, o = {}) => { const f = fonts(); return rows(f.paint(f.layout(t), { align: 'left', pad: 0, ...o }), names); };

  it('the shadow is a quarter of the colour, one down and right', () => {
    expect(paint('i', { shadow: true, pad: 1 })).toEqual(['....', '.#..', '.#s.', '.#s.', '.#s.', '.#s.', '.#s.', '.#s.', '..s.', '....', '....']);
    expect(paint({ text: 'i', color: 'red' }, { shadow: true, pad: 1 })[3]).toBe('.rd.');
  });

  it('bold is drawn twice, underlined and struck lines begin one before', () => {
    expect(paint({ text: 'i', bold: true })[0]).toBe('##.');
    expect(paint({ text: 'i', underlined: true }, { pad: 1 })[9]).toBe('###.');
    expect(paint({ text: 'l', strikethrough: true }, { pad: 1 }).slice(4, 6)).toEqual(['####.', '.##..']);
  });

  it('italics lean by a pixel in four', () => {
    const f = fonts(), b = f.paint(f.layout({ text: 'i', italic: true }), { align: 'left', pad: 2, scale: 1 });
    expect(rows(b, names).slice(2, 9)).toEqual(['...#..', '...#..', '..#...', '..#...', '..#...', '..#...', '.#....'].map(r => r));
    expect(f.layout({ text: 'i', italic: true })[0].fine).toBe(true);
  });

  it('an outline goes around every letter, under it', () => {
    expect(paint('i', { outline: 0, pad: 1 }).slice(0, 2)).toEqual(['kkk.', 'k#k.']);
  });

  it('obfuscated text shows other letters of the same width', () => {
    const f = fonts(), l = f.layout({ text: 'a', obfuscated: true });
    expect(l[0].animated).toBe(true);
    expect(f.width(l[0].runs)).toBe(6);
  });

  it('a character no page has comes from the fallback, else it is a box', () => {
    expect(fonts().width('\u4e2d')).toBe(6);
    expect(fonts().width('\n\u0007')).toBe(0);
    const drawn: string[] = [];
    const ctx: GlyphCanvas = {
      font: '', measureText: () => ({ width: 32 }), clearRect: () => undefined, fillText: (s) => { drawn.push(s); },
      getImageData: (_x, _y, w, h) => { const b = bitmap(w, h); pixels(b)[10 * w + 6] = 0xffffffff; return b; },
    };
    const f = fonts(browserGlyphs(ctx));
    expect(f.width('\u4e2d')).toBe(9);
    f.width('\u4e2d');
    expect(drawn).toEqual(['\u4e2d']);
    expect(f.layout('\u4e2d')[0].fine).toBe(true);
  });

  it('the old unicode pages: half as large, there when they are loaded', () => {
    const sizes = new Uint8Array(65536), image = bitmap(256, 256);
    sizes[0x4e2d] = 0x2d; // columns 2 to 13
    pixels(image).fill(0xffffffff);
    let loaded: Bitmap | null = null;
    const asked: number[] = [], f = fonts(undefined, { sizes, whole: true, page: (n) => { asked.push(n); return loaded; } });
    expect([f.width('\u4e2d'), f.width('\u4e2d')]).toEqual([6, 6]);
    expect(asked).toEqual([0x4e]);
    loaded = image;
    f.refresh();
    expect(f.width('\u4e2d')).toBe(7);
    // bold and shadow are half a pixel off
    expect(f.width(f.runs({ text: '\u4e2d', bold: true }))).toBe(8);
    const picture = f.paint(f.layout('\u4e2d'), { align: 'left', pad: 0 });
    expect([picture.scale, picture.width, picture.height]).toEqual([2, 14, 18]);
    expect(rows(picture, names)[0]).toBe('############..');
  });
});

describe('painter', () => {
  it('puts one colour over another', () => {
    expect(over(0, 0x80ffffff)).toBe(0x80ffffff);
    expect(over(0xff000000, 0x80ffffff)).toBe(0xff808080);
    expect(over(0x80000000, 0x80ffffff) >>> 24).toBe(0xc0);
  });

  it('copies a part of a picture, larger, mirrored and tinted', () => {
    const src = bitmap(2, 1), px = pixels(src);
    px[0] = 0xffffffff; px[1] = 0xff000000;
    const names = { 0xffffffff: '#', 0xff000000: 'k', 0xffff0000: 'r' };
    const to = (f: (p: Painter) => void) => { const b = bitmap(4, 2), p = new Painter(b, 1); f(p); return rows(b, names); };
    expect(to(p => p.blit(src, 0, 0, 2, 1, 0, 0, 4, 2))).toEqual(['##kk', '##kk']);
    expect(to(p => p.blit(src, 2, 0, -2, 1, 1, 0))).toEqual(['.k#.', '....']);
    expect(to(p => p.blit(src, 0, 0, 1, 1, 3, 1, 1, 1, 0xffff0000))).toEqual(['....', '...r']);
    expect(to(p => p.clip(1, 0, 2, 1).fill(0, 0, 4, 2, 0xffffffff))).toEqual(['.##.', '....']);
    expect(to(p => p.at(1, 0, 2).fill(0, 0, 1, 1, 0xff000000))).toEqual(['.kk.', '.kk.']);
  });
});
