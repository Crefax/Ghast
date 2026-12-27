//! Matrices: the transformations in the item files, the places 1.8.9 puts items in, and back from a matrix
//! to angles, translation and scale.

use serde_json::Value;

use super::data::{Matrix, Transform, num};

/// Column-major, as OpenGL has it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mat(pub [f64; 16]);

impl Mat {
    pub const ONE: Mat = Mat([
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ]);

    #[must_use]
    pub fn at(x: f64, y: f64, z: f64) -> Mat {
        let mut m = Mat::ONE;
        (m.0[12], m.0[13], m.0[14]) = (x, y, z);
        m
    }

    #[must_use]
    pub fn scale(x: f64, y: f64, z: f64) -> Mat {
        let mut m = Mat::ONE;
        (m.0[0], m.0[5], m.0[10]) = (x, y, z);
        m
    }

    /// Turned about an axis (0 x, 1 y, 2 z) by degrees, right-handed.
    #[must_use]
    pub fn turn(axis: usize, degrees: f64) -> Mat {
        // (quarter turns without the noise of pi)
        let (sin, cos) = match degrees.rem_euclid(360.0) {
            0.0 => (0.0, 1.0),
            90.0 => (1.0, 0.0),
            180.0 => (0.0, -1.0),
            270.0 => (-1.0, 0.0),
            d => d.to_radians().sin_cos(),
        };
        let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
        let mut m = Mat::ONE;
        (m.0[4 * a + a], m.0[4 * a + b]) = (cos, sin);
        (m.0[4 * b + a], m.0[4 * b + b]) = (-sin, cos);
        m
    }

    /// First `after`, then `self`, on the points.
    #[must_use]
    pub fn then(&self, after: Mat) -> Mat {
        let part = |i: usize, k: usize| self.0[4 * k + i % 4] * after.0[i / 4 * 4 + k];
        Mat(std::array::from_fn(|i| (0..4).map(|k| part(i, k)).sum()))
    }

    /// The matrix of a unit quaternion.
    fn quaternion([x, y, z, w]: [f64; 4]) -> Mat {
        let mut m = Mat::ONE;
        m.0[0] = 1.0 - 2.0 * (y * y + z * z);
        m.0[1] = 2.0 * (x * y + z * w);
        m.0[2] = 2.0 * (x * z - y * w);
        m.0[4] = 2.0 * (x * y - z * w);
        m.0[5] = 1.0 - 2.0 * (x * x + z * z);
        m.0[6] = 2.0 * (y * z + x * w);
        m.0[8] = 2.0 * (x * z + y * w);
        m.0[9] = 2.0 * (y * z - x * w);
        m.0[10] = 1.0 - 2.0 * (x * x + y * y);
        m
    }

    /// The `transformation` of an item file: 16 numbers row by row, or translation, rotations and scale.
    #[must_use]
    pub fn parse(v: &Value) -> Mat {
        if let Some(rows) = numbers::<16>(v) {
            return Mat(std::array::from_fn(|i| rows[i % 4 * 4 + i / 4]));
        }
        let turned = |v: &Value| {
            if let Some(q) = numbers::<4>(v) {
                return Mat::quaternion(q);
            }
            let Some([x, y, z]) = numbers::<3>(&v["axis"]) else {
                return Mat::ONE;
            };
            let (sin, cos) = (v["angle"].as_f64().unwrap_or(0.0) / 2.0).sin_cos();
            Mat::quaternion([x * sin, y * sin, z * sin, cos])
        };
        let [x, y, z] = numbers(&v["translation"]).unwrap_or([0.0; 3]);
        let [sx, sy, sz] = numbers(&v["scale"]).unwrap_or([1.0; 3]);
        Mat::at(x, y, z)
            .then(turned(&v["left_rotation"]))
            .then(Mat::scale(sx, sy, sz))
            .then(turned(&v["right_rotation"]))
    }

    /// As the page gets it.
    #[must_use]
    pub fn written(&self) -> Matrix {
        Matrix(self.0.map(num))
    }

    /// Taken apart into the angles about x, y and z (applied in the order z, y, x), the translation and the
    /// scale. The matrix must be made of nothing else.
    #[must_use]
    pub fn transform(&self) -> Transform {
        let m = |row: usize, column: usize| self.0[4 * column + row];
        let length = |c: usize| (0..3).map(|r| m(r, c).powi(2)).sum::<f64>().sqrt();
        let mut scale = [0, 1, 2].map(length);
        let minor = |a: usize, b: usize| m(1, a) * m(2, b) - m(2, a) * m(1, b);
        if m(0, 0) * minor(1, 2) - m(0, 1) * minor(0, 2) + m(0, 2) * minor(0, 1) < 0.0 {
            scale[0] = -scale[0];
        }
        let r = |row: usize, column: usize| match scale[column] {
            0.0 => f64::from(u8::from(row == column)),
            s => m(row, column) / s,
        };
        let y = r(0, 2).clamp(-1.0, 1.0).asin();
        let (x, z) = if r(0, 2).abs() < 1.0 - 1e-9 {
            ((-r(1, 2)).atan2(r(2, 2)), (-r(0, 1)).atan2(r(0, 0)))
        } else {
            // (x and z turn about the same axis: all of it in x)
            (r(2, 1).atan2(r(1, 1)), 0.0)
        };
        let [x, y, z] = [x, y, z].map(f64::to_degrees);
        let [sx, sy, sz] = scale;
        [x, y, z, m(0, 3), m(1, 3), m(2, 3), sx, sy, sz].map(|v| num(v + 0.0))
    }
}

/// A list of exactly this many numbers.
pub fn numbers<const N: usize>(v: &Value) -> Option<[f64; N]> {
    let list: Vec<f64> = v.as_array()?.iter().filter_map(Value::as_f64).collect();
    list.try_into().ok()
}

// ---- 1.8.9 -------------------------------------------------------------------------------------

/// How 1.8.9 treats a model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Flat,
    Boxes,
    /// Drawn by the renderer of block entities; `Chest`: a block (it is held in another way).
    Chest,
    Skull,
    Banner,
}

/// Where 1.8.9 shows an item with the raw transform `own` of its model, seen from where the later versions
/// start: `place` counts as in [`super::data::CONTEXTS`]. `None`: a place it does not have.
///
/// Its items hang at the arm in another way, are drawn at twice the size and shrunk by half around the
/// transform, and turned for the slot by code. All of it can be moved into the transform.
#[must_use]
pub fn place_1_8(place: usize, own: Mat, shape: Shape) -> Option<Mat> {
    let half = Mat::scale(0.5, 0.5, 0.5);
    let twice = Mat::scale(2.0, 2.0, 2.0);
    let flat = shape == Shape::Flat;
    let own = own.then(half);
    Some(match place {
        // third person: out of the later versions' hand, into its own
        0 => {
            let from_arm = Mat::at(-0.0625, -0.125, 0.625)
                .then(Mat::turn(1, 180.0))
                .then(Mat::turn(0, 90.0));
            let hand = from_arm.then(Mat::at(-0.0625, 0.4375, 0.0625));
            let hand = if shape == Shape::Chest {
                hand.then(Mat::at(0.0, 0.1875, -0.3125))
                    .then(Mat::turn(0, 20.0))
                    .then(Mat::turn(1, 45.0))
                    .then(Mat::scale(-0.375, -0.375, 0.375))
            } else {
                hand
            };
            hand.then(twice).then(own)
        }
        // first person
        2 => Mat::turn(1, 45.0)
            .then(Mat::scale(0.4, 0.4, 0.4))
            .then(twice)
            .then(own),
        // head
        4 => twice.then(own),
        // slot
        5 => {
            let slot = Mat::scale(1.0 / 16.0, -1.0 / 16.0, 1.0 / 16.0);
            let turned = if flat {
                Mat::scale(32.0, 32.0, -32.0).then(Mat::turn(0, 180.0))
            } else {
                Mat::scale(20.0, 20.0, -20.0)
                    .then(Mat::turn(0, 210.0))
                    .then(Mat::turn(1, -135.0))
            };
            slot.then(turned).then(own)
        }
        // on the ground, a quarter block (times the scale of its own) above the bobbing
        6 => {
            let shown = if flat { own } else { half.then(own) };
            let height = |m: &Mat| (m.0[4].powi(2) + m.0[5].powi(2) + m.0[6].powi(2)).sqrt();
            let lift = 0.25 * (2.0 * height(&own) - height(&shown));
            Mat::at(0.0, lift, 0.0).then(shown)
        }
        // item frame
        7 => {
            let turned = Mat::turn(
                1,
                if flat || shape == Shape::Skull {
                    180.0
                } else {
                    0.0
                },
            );
            turned.then(if flat { twice.then(own) } else { own })
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::super::data::Num;
    use super::*;

    /// The matrix of a transform: the way back.
    fn matrix([rx, ry, rz, tx, ty, tz, sx, sy, sz]: [f64; 9]) -> Mat {
        Mat::at(tx, ty, tz)
            .then(Mat::turn(0, rx))
            .then(Mat::turn(1, ry))
            .then(Mat::turn(2, rz))
            .then(Mat::scale(sx, sy, sz))
    }

    fn near(a: Transform, b: [f64; 9], by: f64) -> bool {
        a.iter().zip(b).all(|(a, b)| (a.0 - b).abs() <= by)
    }

    #[test]
    fn a_matrix_comes_apart_into_what_it_is_made_of() {
        for t in [
            [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            [30.0, 45.0, -20.0, 1.0, -2.0, 0.5, 0.375, 0.5, 2.0],
            [-80.0, -80.0, 170.0, 0.0, 0.1, 0.0, 1.0, 1.0, 1.0],
            [75.0, 90.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        ] {
            let got = matrix(t).transform();
            assert!(near(got, t, 2e-6), "{t:?}: {got:?}");
        }
        // mirrored: another way to write the same matrix
        let mirrored = matrix([10.0, 20.0, 30.0, 0.0, 0.0, 0.0, 1.0, -1.0, 1.0]);
        let back = matrix(mirrored.transform().map(|n| n.0));
        assert!(
            back.0
                .iter()
                .zip(mirrored.0)
                .all(|(a, b)| (a - b).abs() < 1e-5)
        );
    }

    #[test]
    fn the_files_transformations() {
        let half = 0.5f64.sqrt();
        let parts = Mat::parse(&json!({
            "translation": [0.5, 1.5, 0.25],
            "left_rotation": [half, 0.0, 0.0, half],
            "scale": [1.0, 2.0, 3.0],
            "right_rotation": {"axis": [0.0, 1.0, 0.0], "angle": 0.0},
        }));
        let want = matrix([90.0, 0.0, 0.0, 0.5, 1.5, 0.25, 1.0, 2.0, 3.0]);
        assert!(
            parts
                .0
                .iter()
                .zip(want.0)
                .all(|(a, b)| (a - b).abs() < 1e-9)
        );
        // row by row in the file
        let rows = Mat::parse(&json!([1, 0, 0, 7, 0, 1, 0, 8, 0, 0, 1, 9, 0, 0, 0, 1]));
        assert_eq!(rows, Mat::at(7.0, 8.0, 9.0));
        assert_eq!(Mat::parse(&json!({})), Mat::ONE);
        assert_eq!(Mat::parse(&json!("?")).written(), Matrix::default());
        assert_eq!(Mat::ONE.transform()[0], Num(0.0));
    }

    /// 1.9 moved the transforms of the models over to the hands it introduced: ours come out the same.
    #[test]
    fn places_of_1_8_as_1_9_wrote_them() {
        /// Angles, sixteenths, scale.
        type Raw = ([f64; 3], [f64; 3], f64);
        const NONE: Raw = ([0.0; 3], [0.0; 3], 1.0);
        // (1.8.9 turns about y before x)
        let old = |([rx, ry, rz], t, s): Raw| {
            let [x, y, z] = t.map(|t| t / 16.0);
            Mat::at(x, y, z)
                .then(Mat::turn(1, ry))
                .then(Mat::turn(0, rx))
                .then(Mat::turn(2, rz))
                .then(Mat::scale(s, s, s))
        };
        let new = |([rx, ry, rz], t, s): Raw| {
            let [x, y, z] = t.map(|t| t / 16.0);
            matrix([rx, ry, rz, x, y, z, s, s, s])
        };
        // their chest stands the other way round in the file, ours is turned with its tree
        let round = Mat::turn(1, 180.0);
        let same = |shape, m: Mat| {
            if shape == Shape::Chest {
                m.then(round)
            } else {
                m
            }
        };
        let cases: [(&str, usize, Shape, Raw, Raw, f64); 11] = [
            (
                "a sword",
                0,
                Shape::Flat,
                ([0.0, 90.0, -35.0], [0.0, 1.25, -3.5], 0.85),
                ([0.0, -90.0, 55.0], [0.0, 4.0, 0.5], 0.85),
                0.04,
            ),
            (
                "a fishing rod",
                0,
                Shape::Flat,
                ([180.0, 90.0, -35.0], [0.0, 0.0, -3.5], 0.85),
                ([0.0, 90.0, 55.0], [0.0, 4.0, 2.5], 0.85),
                0.04,
            ),
            // (an apple they turned round on this occasion: 0 there)
            (
                "an apple",
                0,
                Shape::Flat,
                ([-90.0, 0.0, 0.0], [0.0, 1.0, -3.0], 0.55),
                ([0.0, 180.0, 0.0], [0.0, 3.0, 1.0], 0.55),
                1e-6,
            ),
            (
                "an item in view",
                2,
                Shape::Flat,
                ([0.0, -135.0, 25.0], [0.0, 4.0, 2.0], 1.7),
                ([0.0, -90.0, 25.0], [1.13, 3.2, 1.13], 0.68),
                1e-3,
            ),
            ("in a slot", 5, Shape::Flat, NONE, NONE, 1e-6),
            (
                "on the ground",
                6,
                Shape::Flat,
                NONE,
                ([0.0; 3], [0.0, 2.0, 0.0], 0.5),
                1e-6,
            ),
            (
                "in a frame",
                7,
                Shape::Flat,
                NONE,
                ([0.0, 180.0, 0.0], [0.0; 3], 1.0),
                1e-6,
            ),
            (
                "a block in view",
                2,
                Shape::Boxes,
                NONE,
                ([0.0, 45.0, 0.0], [0.0; 3], 0.4),
                1e-6,
            ),
            (
                "a block in a slot",
                5,
                Shape::Boxes,
                NONE,
                ([30.0, 225.0, 0.0], [0.0; 3], 0.625),
                1e-6,
            ),
            (
                "a block on the ground",
                6,
                Shape::Boxes,
                NONE,
                ([0.0; 3], [0.0, 3.0, 0.0], 0.25),
                1e-6,
            ),
            (
                "a chest in a slot",
                5,
                Shape::Chest,
                NONE,
                ([30.0, 45.0, 0.0], [0.0; 3], 0.625),
                1e-6,
            ),
        ];
        for (what, place, shape, from, to, by) in cases {
            let got = same(shape, place_1_8(place, old(from), shape).unwrap());
            let far = got.0.iter().zip(new(to).0).map(|(a, b)| (a - b).abs());
            let far = far.fold(0.0, f64::max);
            println!("{what}: {far:.4} {:?}", got.transform().map(|n| n.0));
            assert!(far <= by, "{what}: {far} {:?}", got.transform());
        }
        // blocks in the hand they set anew, by eye: the same size, a little further round
        for (shape, from) in [
            (
                Shape::Boxes,
                ([10.0, -45.0, 170.0], [0.0, 1.5, -2.75], 0.375),
            ),
            (Shape::Chest, NONE),
        ] {
            let got = place_1_8(0, old(from), shape).unwrap().transform();
            println!("{shape:?} in the hand: {:?}", got.map(|n| n.0));
            assert!((got[8].0 - 0.375).abs() < 1e-6, "{shape:?}: {got:?}");
        }
        assert_eq!(place_1_8(1, Mat::ONE, Shape::Flat), None);
        assert_eq!(place_1_8(8, Mat::ONE, Shape::Flat), None);
    }
}
