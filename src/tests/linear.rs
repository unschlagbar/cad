use super::Random;
use crate::math::linear::{Added, RowBasis, SparseRows, dot, solve_damped};

fn rows(dense: &[&[f64]]) -> SparseRows {
    let mut a = SparseRows::new(dense[0].len());
    for row in dense {
        a.push_row(row.iter().copied().enumerate());
    }
    a
}

/// `(A Aᵀ + s I) y` for checking a solution.
fn damped_times(a: &SparseRows, shift: f64, y: &[f64]) -> Vec<f64> {
    let aty = a.transpose_times(y);
    (0..a.rows()).map(|r| dot(&a.dense_row(r), &aty) + shift * y[r]).collect()
}

#[test]
fn a_damped_system_is_solved() {
    let a = rows(&[&[1.0, 2.0, 0.0], &[0.0, -1.0, 3.0], &[2.0, 0.0, 1.0]]);
    for shift in [0.0, 0.5] {
        let b = [1.0, -2.0, 4.0];
        let y = solve_damped(&a, shift, &b).unwrap();
        for (got, want) in damped_times(&a, shift, &y).iter().zip(b) {
            assert!((got - want).abs() < 1e-12, "{got} {want}");
        }
    }
    // Two equal rows: singular without a shift.
    let singular = rows(&[&[1.0, 0.0], &[1.0, 0.0]]);
    assert!(solve_damped(&singular, 0.0, &[1.0, 1.0]).is_none());
    assert!(solve_damped(&singular, 1e-3, &[1.0, 1.0]).is_some());
}

/// A long chain of rows, each sharing columns with its neighbours, in a
/// shuffled order: the reordering finds the band.
#[test]
fn a_shuffled_chain_is_solved() {
    let mut random = Random(3);
    let n = 300;
    let mut order: Vec<usize> = (0..n).collect();
    for k in (1..n).rev() {
        order.swap(k, random.integer(k as i64 + 1).unsigned_abs() as usize % (k + 1));
    }
    let mut a = SparseRows::new(n + 1);
    for &k in &order {
        a.push_row([(k, 1.0 + random.next(0.5)), (k + 1, random.next(1.0))]);
    }
    let b: Vec<f64> = (0..n).map(|_| random.next(10.0)).collect();
    let y = solve_damped(&a, 1e-9, &b).unwrap();
    for (got, want) in damped_times(&a, 1e-9, &y).iter().zip(&b) {
        assert!((got - want).abs() < 1e-9);
    }
}

#[test]
fn a_row_made_of_earlier_ones_names_them() {
    let mut basis = RowBasis::new(1e-9);
    assert_eq!(basis.add(&[1.0, 0.0, 0.0]), Added::Independent);
    assert_eq!(basis.add(&[0.0, 0.0, 5.0]), Added::Independent);
    assert_eq!(basis.add(&[1.0, 1.0, 0.0]), Added::Independent);
    // Rows 0 and 2 make it; row 1 does not take part.
    assert_eq!(basis.add(&[0.0, 2.0, 0.0]), Added::Dependent(vec![0, 2]));
    assert_eq!(basis.add(&[0.0, 0.0, 0.0]), Added::Dependent(vec![]));
    assert_eq!(basis.rank(), 3);
    let mut partial = RowBasis::new(1e-9);
    partial.add(&[1.0, 1.0, 0.0]);
    assert!((partial.spans(0) - 0.5).abs() < 1e-12);
    assert_eq!(partial.spans(2), 0.0);
}
