//! Interval arithmetic with outward rounding: the exact result of every
//! operation lies inside the interval it returns.

use super::predicates::{Number, Sign};

/// `lo <= hi`; the exact value lies in `[lo, hi]`.
#[derive(Clone, Copy, Debug)]
pub struct Interval {
    lo: f64,
    hi: f64,
}

impl Interval {
    /// `None` when the interval holds zero: then only exact arithmetic decides.
    pub fn sign(self) -> Option<Sign> {
        if self.lo > 0.0 {
            Some(Sign::Positive)
        } else if self.hi < 0.0 {
            Some(Sign::Negative)
        } else {
            None
        }
    }

    pub fn bounds(self) -> (f64, f64) {
        (self.lo, self.hi)
    }

    /// A rounded-to-nearest result is within one ulp of the exact one.
    fn around(lo: f64, hi: f64) -> Self {
        Self {
            lo: lo.next_down(),
            hi: hi.next_up(),
        }
    }
}

impl Number for Interval {
    fn from_f64(x: f64) -> Self {
        Self { lo: x, hi: x }
    }

    fn plus(&self, other: &Self) -> Self {
        Self::around(self.lo + other.lo, self.hi + other.hi)
    }

    fn minus(&self, other: &Self) -> Self {
        Self::around(self.lo - other.hi, self.hi - other.lo)
    }

    fn times(&self, other: &Self) -> Self {
        let products = [
            self.lo * other.lo,
            self.lo * other.hi,
            self.hi * other.lo,
            self.hi * other.hi,
        ];
        let lo = products.into_iter().fold(f64::INFINITY, f64::min);
        let hi = products.into_iter().fold(f64::NEG_INFINITY, f64::max);
        Self::around(lo, hi)
    }
}
