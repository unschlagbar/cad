//! Unit tests, one file per module under test.

mod app;
mod bench;
mod boolean;
mod bvh;
mod cdt;
mod doc;
mod expansion;
mod extrude;
mod feature_list;
mod revolve;
mod files;
mod hole;
mod import;
mod intersect;
mod interval;
mod io;
mod kernel;
mod linear;
mod math;
mod mesh_index;
mod pacing;
mod predicates;
mod project;
mod properties;
mod region;
mod section;
mod render;
mod selection;
mod self_intersect;
mod soup;
mod sweep;
mod shortcuts;
mod sketch;
mod sketching;
mod transform;

use iron_oxide::rand::hash;

use crate::math::Vec3;

/// Deterministic values in `[-range, range)`.
pub struct Random(pub u32);

impl Random {
    pub fn next(&mut self, range: f64) -> f64 {
        self.0 += 1;
        let high = hash(self.0) as u64;
        self.0 += 1;
        let low = hash(self.0) as u64;
        let unit = ((high << 21) ^ low) as f64 / (1u64 << 53) as f64;
        (unit * 2.0 - 1.0) * range
    }

    pub fn point(&mut self, range: f64) -> Vec3 {
        Vec3::new(self.next(range), self.next(range), self.next(range))
    }

    pub fn integer(&mut self, range: i64) -> i64 {
        self.next(range as f64).floor() as i64
    }
}

