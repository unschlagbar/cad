//! Exact arithmetic on f64 expansions: a value is the exact sum of its
//! components. After Shewchuk, "Adaptive Precision Floating-Point Arithmetic
//! and Fast Robust Geometric Predicates" (1997). Exact as long as no product
//! underflows; needs round-to-nearest-even, the IEEE default.

use super::predicates::{Number, Sign};

/// Components nonoverlapping, in increasing magnitude, none of them zero:
/// zero is the empty expansion.
#[derive(Clone, Debug, Default)]
pub struct Expansion(Components);

/// The components: inline up to `INLINE`, because most expansions are short
/// and a predicate builds hundreds of them.
#[derive(Clone, Debug)]
enum Components {
    Inline(usize, [f64; INLINE]),
    Heap(Vec<f64>),
}

const INLINE: usize = 24;

impl Default for Components {
    fn default() -> Self {
        Self::Inline(0, [0.0; INLINE])
    }
}

impl Components {
    /// Room for `n` components; no more may be pushed.
    fn with_capacity(n: usize) -> Self {
        match n <= INLINE {
            true => Self::default(),
            false => Self::Heap(Vec::with_capacity(n)),
        }
    }

    /// `n` zero components, to be overwritten.
    fn zeros(n: usize) -> Self {
        match n <= INLINE {
            true => Self::Inline(n, [0.0; INLINE]),
            false => Self::Heap(vec![0.0; n]),
        }
    }

    /// Adds `x` unless it is zero.
    fn push(&mut self, x: f64) {
        if x == 0.0 {
            return;
        }
        match self {
            Self::Inline(len, data) => {
                data[*len] = x;
                *len += 1;
            }
            Self::Heap(v) => v.push(x),
        }
    }

    fn truncate(&mut self, n: usize) {
        match self {
            Self::Inline(len, _) => *len = n.min(*len),
            Self::Heap(v) => v.truncate(n),
        }
    }
}

impl std::ops::Deref for Components {
    type Target = [f64];
    fn deref(&self) -> &[f64] {
        match self {
            Self::Inline(len, data) => &data[..*len],
            Self::Heap(v) => v,
        }
    }
}

impl std::ops::DerefMut for Components {
    fn deref_mut(&mut self) -> &mut [f64] {
        match self {
            Self::Inline(len, data) => &mut data[..*len],
            Self::Heap(v) => v,
        }
    }
}

impl Expansion {
    pub fn sign(&self) -> Sign {
        self.0.last().map_or(Sign::Zero, |&top| Sign::of(top))
    }

    /// The value rounded to about one ulp: the components summed from the smallest.
    pub fn estimate(&self) -> f64 {
        self.0.iter().sum()
    }

    fn scaled(&self, b: f64) -> Components {
        let mut h = Components::with_capacity(self.0.len() * 2);
        let Some((&first, rest)) = self.0.split_first() else {
            return h;
        };
        let (mut q, low) = two_product(first, b);
        h.push(low);
        for &e in rest {
            let (high, low) = two_product(e, b);
            let (sum, err) = two_sum(q, low);
            h.push(err);
            let (next, err) = fast_two_sum(high, sum);
            h.push(err);
            q = next;
        }
        h.push(q);
        h
    }
}

impl Number for Expansion {
    fn from_f64(x: f64) -> Self {
        let mut h = Components::default();
        h.push(x);
        Self(h)
    }

    fn plus(&self, other: &Self) -> Self {
        Self(sum(&self.0, &other.0, 1.0))
    }

    fn minus(&self, other: &Self) -> Self {
        Self(sum(&self.0, &other.0, -1.0))
    }

    fn times(&self, other: &Self) -> Self {
        let (long, short) = if self.0.len() >= other.0.len() {
            (self, other)
        } else {
            (other, self)
        };
        let mut product = Components::default();
        for &b in short.0.iter() {
            product = sum(&product, &long.scaled(b), 1.0);
        }
        Self(compress(&product))
    }
}

/// `a + b` and its rounding error, for `|a| >= |b|`.
fn fast_two_sum(a: f64, b: f64) -> (f64, f64) {
    let x = a + b;
    (x, b - (x - a))
}

/// `a + b` and its rounding error.
fn two_sum(a: f64, b: f64) -> (f64, f64) {
    let x = a + b;
    let bv = x - a;
    let av = x - bv;
    (x, (a - av) + (b - bv))
}

/// Splits `a` into two halves of 26 significant bits each (Dekker).
fn split(a: f64) -> (f64, f64) {
    const SPLITTER: f64 = 134217729.0; // 2^27 + 1
    let c = SPLITTER * a;
    let high = c - (c - a);
    (high, a - high)
}

/// `a * b` and its rounding error.
fn two_product(a: f64, b: f64) -> (f64, f64) {
    let x = a * b;
    let (ah, al) = split(a);
    let (bh, bl) = split(b);
    let err = x - ah * bh - al * bh - ah * bl;
    (x, al * bl - err)
}

/// The exact sum of `e` and `f` times `sign` (1 or -1), as Shewchuk's
/// FAST-EXPANSION-SUM with zero elimination: merge by magnitude, then carry
/// the sum upward.
fn sum(e: &[f64], f: &[f64], sign: f64) -> Components {
    let mut g = Components::with_capacity(e.len() + f.len());
    let (mut i, mut j) = (0, 0);
    while i < e.len() && j < f.len() {
        if e[i].abs() <= f[j].abs() {
            g.push(e[i]);
            i += 1;
        } else {
            g.push(sign * f[j]);
            j += 1;
        }
    }
    for &x in &e[i..] {
        g.push(x);
    }
    for &x in &f[j..] {
        g.push(sign * x);
    }

    let mut h = Components::with_capacity(g.len());
    let Some((&first, rest)) = g.split_first() else {
        return h;
    };
    let mut q = first;
    if let Some((&second, rest)) = rest.split_first() {
        let (next, err) = fast_two_sum(second, q);
        h.push(err);
        q = next;
        for &x in rest {
            let (next, err) = two_sum(q, x);
            h.push(err);
            q = next;
        }
    }
    h.push(q);
    h
}

/// The same value in as few components as it takes (Shewchuk's COMPRESS),
/// so products of long expansions stay short.
fn compress(e: &[f64]) -> Components {
    let n = e.len();
    if n == 0 {
        return Components::default();
    }
    let mut h = Components::zeros(n);
    let mut bottom = n - 1;
    let mut q = e[n - 1];
    for &x in e[..n - 1].iter().rev() {
        let (sum, low) = fast_two_sum(q, x);
        if low != 0.0 {
            h[bottom] = sum;
            bottom -= 1;
            q = low;
        } else {
            q = sum;
        }
    }
    let mut top = 0;
    for k in bottom + 1..n {
        let (sum, low) = fast_two_sum(h[k], q);
        if low != 0.0 {
            h[top] = low;
            top += 1;
        }
        q = sum;
    }
    h.truncate(top);
    h.push(q);
    h
}
