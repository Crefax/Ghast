/**
 * Directions and cell indices, shared by everything in the world worker.
 *
 * - Directions are numbers in the order down, up, north, south, west, east; `d ^ 1` is the opposite one.
 * - A cell of a section has the index `x | z << 4 | y << 8`.
 * - The mesher works on a pad: the section with {@link BORDER} cells of its neighbours on every side.
 */

export const DOWN = 0, UP = 1, NORTH = 2, SOUTH = 3, WEST = 4, EAST = 5;
export const DX = [0, 0, 0, 0, -1, 1], DY = [-1, 1, 0, 0, 0, 0], DZ = [0, 0, -1, 1, 0, 0];

/** Two cells: smooth light looks one block past the corner of the block in front of a face. */
export const BORDER = 2;
/** Edge of the pad. */
export const P = 16 + 2 * BORDER;
export const PAD_CELLS = P * P * P;
/** Index steps in the pad. */
export const PX = 1, PZ = P, PY = P * P;
export const padIndex = (x: number, y: number, z: number): number => (x + BORDER) + P * ((z + BORDER) + P * (y + BORDER));
/** Pad index step per direction. */
export const STEP = [-PY, PY, -PZ, PZ, -PX, PX];

/** The four corners of a face as the game's quads list them, `[x, y, z]` with 0 for the low and 1 for the high end. */
export const FACE_CORNERS: ReadonlyArray<ReadonlyArray<readonly [number, number, number]>> = [
  [[0, 0, 1], [0, 0, 0], [1, 0, 0], [1, 0, 1]],
  [[0, 1, 0], [0, 1, 1], [1, 1, 1], [1, 1, 0]],
  [[1, 1, 0], [1, 0, 0], [0, 0, 0], [0, 1, 0]],
  [[0, 1, 1], [0, 0, 1], [1, 0, 1], [1, 1, 1]],
  [[0, 1, 0], [0, 0, 0], [0, 0, 1], [0, 1, 1]],
  [[1, 1, 1], [1, 0, 1], [1, 0, 0], [1, 1, 0]],
];

/** The two axes (0 x, 1 y, 2 z) across a face, and the one through it. */
export const AXIS = [1, 1, 2, 2, 0, 0];
