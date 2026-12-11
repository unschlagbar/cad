//! A round hole: a cylinder subtracted from a body, placed at a point of its
//! surface along the normal there.

use super::{Body, BodyId, Op, Recipe, Solid, Source};
use crate::kernel::Shape;
use crate::math::{Quat, Transform, Vec3};

/// A hole from `at` into a body, `depth` deep against `normal`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hole {
    /// On the body's surface.
    pub at: Vec3,
    /// The surface's outward unit normal at `at`.
    pub normal: Vec3,
    pub diameter: f64,
    pub depth: f64,
}

impl Hole {
    /// A hole at `at` through a body inside the sphere `bounds`, its
    /// diameter a round number near a quarter of the sphere's.
    pub fn through(at: Vec3, normal: Vec3, (center, radius): (Vec3, f64)) -> Self {
        let diameter = round_down(radius / 2.0);
        // From `at` past the sphere's far side, by the cylinder's margin.
        let depth = round_up((at - center).dot(normal) + radius + margin(diameter));
        Self {
            at,
            normal,
            diameter,
            depth,
        }
    }

    /// The cylinder it subtracts. It starts a margin above the surface, so
    /// its cap never lies on a curved surface or near a face it starts on.
    pub fn cylinder(&self) -> Solid {
        let margin = margin(self.diameter);
        let height = self.depth + margin;
        let shape = Shape::Cylinder {
            radius: self.diameter / 2.0,
            height,
        };
        let transform = Transform {
            translation: self.at + self.normal * ((margin - self.depth) / 2.0),
            rotation: Quat::between(Vec3::Z, self.normal),
            scale: Vec3::ONE,
        };
        Solid {
            source: Source::Shape(shape),
            transform,
        }
    }

    /// The bodies that make it in `target`: the cylinder with id `ids[0]`
    /// and the difference with id `ids[1]`.
    pub fn bodies(&self, target: BodyId, ids: [BodyId; 2]) -> Vec<Body> {
        vec![
            Body {
                id: ids[0],
                recipe: Recipe::Solid(self.cylinder()),
            },
            Body {
                id: ids[1],
                recipe: Recipe::Boolean {
                    op: Op::Difference,
                    operands: [target, ids[0]],
                },
            },
        ]
    }
}

/// How far the cylinder reaches above the surface: its radius, more than a
/// curved surface rises over the hole's width unless it is tighter than the
/// hole itself.
fn margin(diameter: f64) -> f64 {
    diameter / 2.0
}

/// The largest of 1, 2 and 5 times a power of ten not above `x`.
fn round_down(x: f64) -> f64 {
    let power = f64::powf(10.0, x.log10().floor());
    let step = [5.0, 2.0, 1.0].into_iter().find(|&s| s * power <= x).unwrap_or(1.0);
    step * power
}

/// `x` rounded up to one significant digit.
fn round_up(x: f64) -> f64 {
    let power = f64::powf(10.0, x.log10().floor());
    (x / power).ceil() * power
}
