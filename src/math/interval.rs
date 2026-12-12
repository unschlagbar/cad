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

    /// A rounded-to-nearest sum is within one ulp of the exact one, and
    /// exact when it is zero. Zero stays zero: one step off it is subnormal,
    /// and arithmetic on subnormals is about a hundred times slower.
    fn around_sum(lo: f64, hi: f64) -> Self {
        Self {
            lo: if lo == 0.0 { lo } else { lo.next_down() },
            hi: if hi == 0.0 { hi } else { hi.next_up() },
        }
    }
}

impl Number for Interval {
    fn from_f64(x: f64) -> Self {
        Self { lo: x, hi: x }
    }

    fn plus(&self, other: &Self) -> Self {
        Self::around_sum(self.lo + other.lo, self.hi + other.hi)
    }

    fn minus(&self, other: &Self) -> Self {
        Self::around_sum(self.lo - other.hi, self.hi - other.lo)
    }

    /// Each product within one ulp, exact with a zero factor; one that
    /// underflows to zero without one is widened.
    fn times(&self, other: &Self) -> Self {
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for (a, b) in [(self.lo, other.lo), (self.lo, other.hi), (self.hi, other.lo), (self.hi, other.hi)] {
            let p = a * b;
            let (down, up) = match a == 0.0 || b == 0.0 {
                true => (0.0, 0.0),
                false => (p.next_down(), p.next_up()),
            };
            lo = lo.min(down);
            hi = hi.max(up);
        }
        Self { lo, hi }
    }
}
