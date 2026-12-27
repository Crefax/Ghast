/// <reference lib="dom" />
/**
 * The pictures of the sky, the weather and what lies over the screen, from the files of the session's own version
 * (shared/gui-data.ts `images`).
 */
import type { AssetRef } from '../shared/data.js';
import { IMAGE_PACKS, type GuiFile, type GuiImageName } from '../shared/gui-data.js';
import { manifestOf } from '../world/dataset.js';

/** By name; a version does not have all of them. */
export type Pictures = Partial<Record<GuiImageName, ImageBitmap>>;

/**
 * Pack 0 has what the sky needs, pack 1 the rest: ask for the second when the first is there. Empty when the version's
 * files have none.
 */
export async function loadPictures(ref: AssetRef, pack: 0 | 1): Promise<Pictures> {
  const { files } = await manifestOf(ref), name = files[IMAGE_PACKS[pack]], out: Pictures = {};
  if (!files.gui || !name) return out;
  const get = async (file: string): Promise<Response> => { const r = await fetch(`v2/${file}`); if (!r.ok) throw new Error(`${file}: HTTP ${r.status}`); return r; };
  const [gui, bytes] = await Promise.all([get(files.gui).then(r => r.json() as Promise<GuiFile>), get(name).then(r => r.arrayBuffer())]);
  await Promise.all(Object.entries(gui.images).map(async ([key, i]) => {
    if ((i.pack ?? 0) !== pack) return;
    out[key as GuiImageName] = await createImageBitmap(new Blob([new Uint8Array(bytes, i.at, i.len)], { type: 'image/png' }), { premultiplyAlpha: 'none', colorSpaceConversion: 'none' });
  }));
  return out;
}

/** A texture for one of them, or null; `repeat`: it goes on beyond its edges; `soft`: filtered. */
export function pictureTexture(gl: WebGL2RenderingContext, img: ImageBitmap | undefined, repeat = false, soft = false): WebGLTexture | null {
  if (!img) return null;
  const t = gl.createTexture()!, wrap = repeat ? gl.REPEAT : gl.CLAMP_TO_EDGE, filter = soft ? gl.LINEAR : gl.NEAREST;
  gl.bindTexture(gl.TEXTURE_2D, t);
  gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, img);
  for (const k of [gl.TEXTURE_MIN_FILTER, gl.TEXTURE_MAG_FILTER]) gl.texParameteri(gl.TEXTURE_2D, k, filter);
  for (const k of [gl.TEXTURE_WRAP_S, gl.TEXTURE_WRAP_T]) gl.texParameteri(gl.TEXTURE_2D, k, wrap);
  return t;
}
