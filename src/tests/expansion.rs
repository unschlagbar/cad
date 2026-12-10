use crate::math::expansion::Expansion;
use crate::math::predicates::{Number, Sign};

fn exact(x: f64) -> Expansion {
    Expansion::from_f64(x)
}

#[test]
fn sums_keep_what_f64_loses() {
    let big = exact(1e100).plus(&exact(1.0)).minus(&exact(1e100));
    assert_eq!(big.sign(), Sign::Positive);
    assert_eq!(big.estimate(), 1.0);
    assert_eq!(big.minus(&exact(1.0)).sign(), Sign::Zero);
    assert_eq!(exact(0.0).sign(), Sign::Zero);
}

/// (1 + 2^-52)^2 = 1 + 2^-51 + 2^-104, which needs two components.
#[test]
fn products_are_exact() {
    let x = exact(1.0 + f64::EPSILON);
    let square = x.times(&x);
    let rest = square
        .minus(&exact(1.0))
        .minus(&exact(2.0 * f64::EPSILON))
        .minus(&exact(f64::EPSILON * f64::EPSILON));
    assert_eq!(rest.sign(), Sign::Zero);
    let tiny = square.minus(&exact(1.0 + 2.0 * f64::EPSILON));
    assert_eq!(tiny.estimate(), f64::EPSILON * f64::EPSILON);
}

/// A long product chain, compared with the same value built another way.
#[test]
fn long_products_agree() {
    let values = [3.0, 1.0 / 3.0, 1e-7 + 1.0, -2.5e12, 0.1, 7.0 / 11.0];
    let product = values.iter().fold(exact(1.0), |p, &v| p.times(&exact(v)));
    let reversed = values.iter().rev().fold(exact(1.0), |p, &v| exact(v).times(&p));
    assert_eq!(product.minus(&reversed).sign(), Sign::Zero);
    let product_f64: f64 = values.iter().product();
    assert!((product.estimate() - product_f64).abs() <= 4.0 * f64::EPSILON * product_f64.abs());
    assert_eq!(product.sign(), Sign::Negative);
}
