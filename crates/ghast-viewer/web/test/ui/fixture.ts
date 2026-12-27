/** A small font for the tests: no picture of the game is needed. */
import { Font, type Fallback, type UnicodeSource } from '../../src/ui/font.js';
import { bitmap, pixels } from '../../src/ui/raster.js';

/** A font of 8×8 cells: every character a solid block as wide as given, 7 high. A space is 4 wide. */
export function blockFont(chars: Record<string, number>, unicode?: UnicodeSource, fallback?: Fallback): Font {
  const names = Object.keys(chars), image = bitmap(names.length * 8, 8), px = pixels(image);
  names.forEach((c, i) => { for (let y = 0; y < 7; y++) for (let x = 0; x < chars[c]; x++) px[y * image.width + i * 8 + x] = 0xffffffff; });
  const set = { x: 0, y: 0, w: 8, h: 8, columns: names.length, height: 8, ascent: 7, chars: names.join(''), advance: names.map(c => chars[c] + 1) };
  return new Font({ spaces: { ' ': 4 }, sets: [set] }, image, unicode, fallback);
}
