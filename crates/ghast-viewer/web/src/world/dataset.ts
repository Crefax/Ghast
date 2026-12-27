/// <reference lib="dom" />
/** The files the world is drawn with: those of the session's own version, built by the server (shared/data.ts). */
import type { AssetManifest, AssetRef, Biome, BlocksFile, Family } from '../shared/data.js';

/** What a recording of wire revision 1 has: 1.8.9's states, whatever the bot played. */
export const REVISION_1: AssetRef = { id: '1.8.9', manifest: 'v2/1.8.9.json' };

/** A data set, as it goes to the worker and the block textures. */
export interface DataSet {
  id: string;
  family: Family;
  blocks: BlocksFile;
  states: ArrayBuffer;
  pack: ArrayBuffer;
  biomes: Biome[];
  colormaps: ArrayBuffer;
}

/** The server cannot build the set now (there is no jar, no way to download one): it says why. */
export class NoData extends Error {}

const manifests = new Map<string, Promise<AssetManifest>>();

/** The manifest of a set, once per page. The first request of all makes the server build the set: that takes a while. */
export function manifestOf(ref: AssetRef): Promise<AssetManifest> {
  let m = manifests.get(ref.manifest);
  if (!m) {
    m = (async () => {
      const r = await fetch(ref.manifest);
      if (r.status === 503) throw new NoData(((await r.json().catch(() => null)) as { error?: string } | null)?.error ?? 'no data for this version');
      if (!r.ok) throw new Error(`${ref.manifest}: HTTP ${r.status}`);
      return await r.json() as AssetManifest;
    })();
    manifests.set(ref.manifest, m);
    m.catch(() => manifests.delete(ref.manifest)); // asked again, it may be there
  }
  return m;
}

export async function loadDataSet(ref: AssetRef): Promise<DataSet> {
  const manifest = await manifestOf(ref), { files } = manifest;
  const get = async (name: string): Promise<Response> => {
    const r = await fetch(`v2/${name}`);
    if (!r.ok) throw new Error(`${name}: HTTP ${r.status}`);
    return r;
  };
  const bytes = async (name: string): Promise<ArrayBuffer> => (await get(name)).arrayBuffer();
  const [blocks, states, pack, biomes, colormaps] = await Promise.all([
    get(files.blocks).then(r => r.json() as Promise<BlocksFile>), bytes(files.states), bytes(files.blockPack),
    get(files.biomes).then(r => r.json() as Promise<{ biomes: Biome[] }>), bytes(files.colormaps),
  ]);
  return { id: manifest.id, family: manifest.family, blocks, states, pack, biomes: biomes.biomes, colormaps };
}
