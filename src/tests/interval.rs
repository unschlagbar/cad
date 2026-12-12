use crate::math::interval::Interval;
use crate::math::predicates::Number;

fn at(x: f64) -> Interval {
    Interval::from_f64(x)
}

/// An exact zero stays zero, so nothing after it runs on subnormals.
#[test]
fn exact_zeros_stay_zero() {
    assert_eq!(at(0.3).minus(&at(0.3)).bounds(), (0.0, 0.0));
    assert_eq!(at(-2.5).plus(&at(2.5)).bounds(), (0.0, 0.0));
    assert_eq!(at(0.0).times(&at(1e300)).bounds(), (0.0, 0.0));
    let around = at(0.1).plus(&at(0.2));
    assert_eq!(around.times(&at(0.0)).bounds(), (0.0, 0.0));
}

/// Rounded results are widened to hold the exact value, a product that
/// underflows to zero included.
#[test]
fn rounded_results_hold_the_exact_value() {
    let (lo, hi) = at(0.1).plus(&at(0.2)).bounds();
    assert!(lo < 0.1 + 0.2 && 0.1 + 0.2 < hi);
    let (lo, hi) = at(1e-200).times(&at(1e-200)).bounds();
    assert!(lo < 0.0 && 0.0 < hi);
    let (lo, hi) = at(1e-200).times(&at(-1e-200)).bounds();
    assert!(lo < 0.0 && 0.0 < hi);
}
