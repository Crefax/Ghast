//! Line of sight from the eyes to a block, for [`crate::Goal::Reach`]: the version's own
//! crosshair ray (`ghast_physics::pick`, outline shapes, no fluids), aimed at points inside the
//! block until one ray's first block hit is that block.

use crate::Version;
use crate::physics::SourceView;
use crate::world::BlockSource;

/// Eye height of a standing player (every supported version).
pub(crate) const EYE_HEIGHT: f64 = 1.62;

/// Default survival block reach (every supported version: 1.8.9 to 1.16.5 `REACH`, 26.x the
/// `block_interaction_range` attribute's default).
pub(crate) const REACH: f64 = 4.5;

/// The points of a block the rays aim at, as offsets in the block (the centre first).
const AIM: [f64; 3] = [0.5, 0.15, 0.85];

/// Squared distance from `eye` to the nearest point of block `b`'s cube.
pub(crate) fn cube_dist2(eye: [f64; 3], b: [i32; 3]) -> f64 {
    let mut d2 = 0.0;
    for i in 0..3 {
        let lo = f64::from(b[i]);
        let d = (lo - eye[i]).max(0.0).max(eye[i] - (lo + 1.0));
        d2 += d * d;
    }
    d2
}

/// Whether a ray of length `range` from `eye` hits block `b` first (the player can target it
/// from there).
pub(crate) fn sees<S: BlockSource + ?Sized>(
    version: Version,
    src: &S,
    eye: [f64; 3],
    b: [i32; 3],
    range: f64,
) -> bool {
    if cube_dist2(eye, b) > range * range {
        return false;
    }
    for &ox in &AIM {
        for &oy in &AIM {
            for &oz in &AIM {
                let q = [
                    f64::from(b[0]) + ox,
                    f64::from(b[1]) + oy,
                    f64::from(b[2]) + oz,
                ];
                let d = [q[0] - eye[0], q[1] - eye[1], q[2] - eye[2]];
                let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                if len < 1e-9 {
                    return true;
                }
                let s = range / len;
                let end = [eye[0] + d[0] * s, eye[1] + d[1] * s, eye[2] + d[2] * s];
                if hit(version, src, eye, end) == Some(b) {
                    return true;
                }
            }
        }
    }
    false
}

/// The first block the ray `from -> to` hits (outline shapes, no fluids).
fn hit<S: BlockSource + ?Sized>(
    version: Version,
    src: &S,
    from: [f64; 3],
    to: [f64; 3],
) -> Option<[i32; 3]> {
    use ghast_physics::pick;
    match version {
        #[cfg(feature = "v1_8")]
        Version::V1_8 => {
            let w = SourceView::<crate::physics::P18, S>::new(src);
            pick::v1_8::clip(&w, from, to, false, false)
                .filter(|h| h.is_block())
                .map(|h| h.pos)
        }
        #[cfg(feature = "v1_12_2")]
        Version::V1_12 => {
            let w = SourceView::<crate::physics::P12, S>::new(src);
            pick::v1_12::clip(&w, from, to, false, false)
                .filter(|h| h.is_block())
                .map(|h| h.pos)
        }
        #[cfg(feature = "v1_16_5")]
        Version::V1_16_5 => {
            let w = SourceView::<crate::physics::P16, S>::new(src);
            Some(pick::v1_16_5::clip(&w, from, to, None))
                .filter(|h| h.is_block())
                .map(|h| h.pos)
        }
        #[cfg(feature = "v26_1")]
        Version::V26_1 => {
            let w = SourceView::<crate::physics::P26, S>::new(src);
            Some(pick::v26_1::clip(&w, from, to, None))
                .filter(|h| h.is_block())
                .map(|h| h.pos)
        }
        #[cfg(feature = "v26_2")]
        Version::V26_2 => {
            let w = SourceView::<crate::physics::P262, S>::new(src);
            Some(pick::v26_2::clip(&w, from, to, None))
                .filter(|h| h.is_block())
                .map(|h| h.pos)
        }
        #[cfg(feature = "v26_3")]
        Version::V26_3 => {
            let w = SourceView::<crate::physics::P263, S>::new(src);
            Some(pick::v26_3::clip(&w, from, to, None))
                .filter(|h| h.is_block())
                .map(|h| h.pos)
        }
        #[cfg(feature = "v26_4")]
        Version::V26_4 => {
            let w = SourceView::<crate::physics::P264, S>::new(src);
            Some(pick::v26_4::clip(&w, from, to, None))
                .filter(|h| h.is_block())
                .map(|h| h.pos)
        }
    }
}
