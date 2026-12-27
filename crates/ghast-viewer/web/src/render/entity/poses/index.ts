/** All poses by the name of the model's class (shared/entity-data.ts `Pose`), and what a class without one gets. */
import type { Pose as PoseInfo } from '../../../shared/entity-data.js';
import type { Rig } from '../rig.js';
import { BEASTS } from './beasts.js';
import { HUMANOIDS } from './humanoid.js';
import { legsOf, look, stride, trot, type PoseOf } from './kit.js';
import { MOUNTS } from './mounts.js';
import { OBJECTS } from './objects.js';
import { OTHERS } from './others.js';
import { SWIMMERS } from './swimmers.js';

export type { Pose, PoseOf } from './kit.js';
export const POSES: Readonly<Record<string, PoseOf>> = { ...HUMANOIDS, ...BEASTS, ...MOUNTS, ...SWIMMERS, ...OTHERS, ...OBJECTS };

/** Whether a class, or one it extends, has its own pose. */
export function poseName(name: string, poses: Record<string, PoseInfo>): string | undefined {
  for (let n: string | undefined = name, i = 0; n && i < 8; n = poses[n]?.base, i++) {
    if (POSES[n]) return n;
    // `adult_wolf` where only `wolf` is known
    const plain = n.replace(/^adult_/, '');
    if (POSES[plain]) return plain;
  }
  return undefined;
}

/** For a class nobody knows: it stands as it was made, looks about and walks with the legs it has. */
export const unknown: PoseOf = (r: Rig) => {
  const head = r.joint('head'), legs = legsOf(r), right = r.joint('right_leg'), left = r.joint('left_leg'), four = r.has('right_hind_leg');
  return (v) => { if (r.has('head')) look(head, v); if (four) trot(legs, v); else stride(right, left, v); };
};
