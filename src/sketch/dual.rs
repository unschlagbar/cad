//! Forward-mode dual numbers: a value and its derivatives by up to `SLOTS`
//! unknowns, so each constraint's Jacobian row comes from its residual.

use std::ops::{Add, Div, Mul, Neg, Sub};

/// The most unknowns one constraint reads: four points.
pub const SLOTS: usize = 8;

#[derive(Clone, Copy, Debug)]
pub struct Dual {
    pub value: f64,
    pub grad: [f64; SLOTS],
}

impl Dual {
    pub const fn constant(value: f64) -> Self {
        Self {
            value,
            grad: [0.0; SLOTS],
        }
    }

    pub fn variable(value: f64, slot: usize) -> Self {
        let mut grad = [0.0; SLOTS];
        grad[slot] = 1.0;
        Self { value, grad }
    }

    /// The derivative at zero is taken as zero, where a length's is undefined.
    pub fn sqrt(self) -> Self {
        let value = self.value.sqrt();
        let f = if value > 0.0 { 0.5 / value } else { 0.0 };
        self.map(value, f)
    }

    pub fn abs(self) -> Self {
        if self.value < 0.0 { -self } else { self }
    }

    fn map(self, value: f64, derivative: f64) -> Self {
        Self {
            value,
            grad: self.grad.map(|g| g * derivative),
        }
    }
}

impl Add for Dual {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Self {
            value: self.value + o.value,
            grad: std::array::from_fn(|k| self.grad[k] + o.grad[k]),
        }
    }
}

impl Sub for Dual {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        Self {
            value: self.value - o.value,
            grad: std::array::from_fn(|k| self.grad[k] - o.grad[k]),
        }
    }
}

impl Mul for Dual {
    type Output = Self;
    fn mul(self, o: Self) -> Self {
        Self {
            value: self.value * o.value,
            grad: std::array::from_fn(|k| self.grad[k] * o.value + o.grad[k] * self.value),
        }
    }
}

impl Div for Dual {
    type Output = Self;
    fn div(self, o: Self) -> Self {
        let q = self.value / o.value;
        Self {
            value: q,
            grad: std::array::from_fn(|k| (self.grad[k] - q * o.grad[k]) / o.value),
        }
    }
}

impl Mul<f64> for Dual {
    type Output = Self;
    fn mul(self, s: f64) -> Self {
        self.map(self.value * s, s)
    }
}

impl Neg for Dual {
    type Output = Self;
    fn neg(self) -> Self {
        self.map(-self.value, -1.0)
    }
}
