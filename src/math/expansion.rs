//! Exact arithmetic on f64 expansions: a value is the exact sum of its
//! components. After Shewchuk, "Adaptive Precision Floating-Point Arithmetic
//! and Fast Robust Geometric Predicates" (1997). Exact as long as no product
//! underflows; needs round-to-nearest-even, the IEEE default.

use super::predicates::{Number, Sign};

/// Components nonoverlapping, in increasing magnitude, none of them zero:
/// zero is the empty expansion.
#[derive(Clone, Debug, Default)]
pub struct Expansion(Vec<f64>);

impl Expansion {
    pub fn sign(&self) -> Sign {
        self.0.last().map_or(Sign::Zero, |&top| Sign::of(top))
    }

    /// The value rounded to about one ulp: the components summed from the smallest.
    pub fn estimate(&self) -> f64 {
        self.0.iter().sum()
    }

    fn scaled(&self, b: f64) -> Vec<f64> {
        let mut h = Vec::with_capacity(self.0.len() * 2);
        let Some((&first, rest)) = self.0.split_first() else {
            return h;
        };
        let (mut q, low) = two_product(first, b);
        push(&mut h, low);
        for &e in rest {
            let (high, low) = two_product(e, b);
            let (sum, err) = two_sum(q, low);
            push(&mut h, err);
            let (next, err) = fast_two_sum(high, sum);
            push(&mut h, err);
            q = next;
        }
        push(&mut h, q);
        h
    }
}

impl Number for Expansion {
    fn from_f64(x: f64) -> Self {
        let mut h = Vec::new();
        push(&mut h, x);
        Self(h)
    }

    fn plus(&self, other: &Self) -> Self {
        Self(sum(&self.0, &other.0))
    }

    fn minus(&self, other: &Self) -> Self {
        let negated: Vec<f64> = other.0.iter().map(|&c| -c).collect();
        Self(sum(&self.0, &negated))
    }

    fn times(&self, other: &Self) -> Self {
        let (long, short) = if self.0.len() >= other.0.len() {
            (self, other)
        } else {
            (other, self)
        };
        let mut product = Vec::new();
        for &b in &short.0 {
            product = sum(&product, &long.scaled(b));
        }
        Self(compress(&product))
    }
}

fn push(h: &mut Vec<f64>, x: f64) {
    if x != 0.0 {
        h.push(x);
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

/// The exact sum of two expansions (Shewchuk's FAST-EXPANSION-SUM with zero
/// elimination): merge by magnitude, then carry the sum upward.
fn sum(e: &[f64], f: &[f64]) -> Vec<f64> {
    let mut g = Vec::with_capacity(e.len() + f.len());
    let (mut i, mut j) = (0, 0);
    while i < e.len() && j < f.len() {
        if e[i].abs() <= f[j].abs() {
            g.push(e[i]);
            i += 1;
        } else {
            g.push(f[j]);
            j += 1;
        }
    }
    g.extend_from_slice(&e[i..]);
    g.extend_from_slice(&f[j..]);

    let mut h = Vec::with_capacity(g.len());
    let Some((&first, rest)) = g.split_first() else {
        return h;
    };
    let mut q = first;
    if let Some((&second, rest)) = rest.split_first() {
        let (next, err) = fast_two_sum(second, q);
        push(&mut h, err);
        q = next;
        for &x in rest {
            let (next, err) = two_sum(q, x);
            push(&mut h, err);
            q = next;
        }
    }
    push(&mut h, q);
    h
}

/// The same value in as few components as it takes (Shewchuk's COMPRESS),
/// so products of long expansions stay short.
fn compress(e: &[f64]) -> Vec<f64> {
    let n = e.len();
    if n == 0 {
        return Vec::new();
    }
    let mut h = vec![0.0; n];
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
    push(&mut h, q);
    h
}
