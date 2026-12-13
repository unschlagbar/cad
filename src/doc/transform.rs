//! What `G`, `R` and `S` do to bodies: a value in global or in each body's
//! own axes, applied around a pivot to the transforms the bodies had when
//! the tool started.

use super::{Command, FeatureId};
use crate::math::{Quat, Transform, Vec3};

/// The smallest scale factor a tool applies: a body never collapses to a
/// plane, and never turns inside out.
const MIN_SCALE: f64 = 1e-3;

/// The axes a value is given in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Space {
    #[default]
    Global,
    /// Each body's own axes, as its rotation turns them.
    Local,
}

impl Space {
    /// The rotation from `space` into the world for a body turned by `rotation`.
    pub fn frame(self, rotation: Quat) -> Quat {
        match self {
            Self::Global => Quat::IDENTITY,
            Self::Local => rotation,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TransformValue {
    /// A displacement, in the space's axes.
    Move(Vec3),
    /// A turn by `angle` radians around `axis` (unit, in the space's axes),
    /// counter-clockwise looking down the axis.
    Rotate { axis: Vec3, angle: f64 },
    /// A factor per axis of the space.
    Scale(Vec3),
}

/// The transforms of `start`'s bodies after `value` around `pivot`, in `space`.
pub fn transformed(
    start: &[(FeatureId, Transform)],
    pivot: Vec3,
    value: TransformValue,
    space: Space,
) -> Command {
    let moves = start.iter().map(|&(id, t)| {
        let frame = space.frame(t.rotation);
        let transform = match value {
            TransformValue::Move(delta) => Transform {
                translation: t.translation + frame.rotate(delta),
                ..t
            },
            TransformValue::Rotate { axis, angle } => {
                let turn = Quat::from_axis_angle(frame.rotate(axis), angle);
                Transform {
                    translation: pivot + turn.rotate(t.translation - pivot),
                    rotation: (turn * t.rotation).normalize(),
                    ..t
                }
            }
            TransformValue::Scale(factors) => {
                let factors = Vec3::from(factors.to_array().map(|f| f.max(MIN_SCALE)));
                let offset = frame.inverse().rotate(t.translation - pivot);
                Transform {
                    translation: pivot + frame.rotate(offset.scale_by(factors)),
                    scale: t.scale.scale_by(body_factors(t.rotation, frame, factors)),
                    ..t
                }
            }
        };
        (id, transform)
    });
    Command::SetTransforms(moves.collect())
}

/// The factor for each of a body's own axes, given factors along the axes of
/// `frame`: each axis takes the factor of the frame axis nearest to it. That
/// is exact while the body's axes line up with the frame's; a body turned
/// against them would need a shear, which a transform cannot hold.
fn body_factors(rotation: Quat, frame: Quat, factors: Vec3) -> Vec3 {
    let factors = factors.to_array();
    let to_frame = frame.inverse() * rotation;
    Vec3::from(to_frame.axes().map(|axis| {
        let along = axis.to_array().map(f64::abs);
        let nearest = (0..3)
            .max_by(|&a, &b| along[a].total_cmp(&along[b]))
            .unwrap();
        factors[nearest]
    }))
}
