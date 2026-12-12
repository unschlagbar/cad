//! Linear algebra for solvers: sparse rows, the damped system `(A Aᵀ + s I)
//! y = b` solved by a Cholesky factor in a narrow envelope, and an
//! orthonormal basis of rows kept in the order they came.

/// A matrix by rows, each row its nonzero entries `(column, value)`.
#[derive(Clone, Debug, Default)]
pub struct SparseRows {
    cols: usize,
    starts: Vec<usize>,
    entries: Vec<(usize, f64)>,
}

impl SparseRows {
    pub fn new(cols: usize) -> Self {
        Self {
            cols,
            starts: vec![0],
            entries: Vec::new(),
        }
    }

    pub fn rows(&self) -> usize {
        self.starts.len() - 1
    }

    /// Adds a row; each column at most once.
    pub fn push_row(&mut self, entries: impl IntoIterator<Item = (usize, f64)>) {
        self.entries.extend(entries.into_iter().filter(|&(_, v)| v != 0.0));
        self.starts.push(self.entries.len());
    }

    pub fn row(&self, r: usize) -> &[(usize, f64)] {
        &self.entries[self.starts[r]..self.starts[r + 1]]
    }

    pub fn dense_row(&self, r: usize) -> Vec<f64> {
        let mut out = vec![0.0; self.cols];
        for &(c, v) in self.row(r) {
            out[c] = v;
        }
        out
    }

    /// `Aᵀ v`.
    pub fn transpose_times(&self, v: &[f64]) -> Vec<f64> {
        let mut out = vec![0.0; self.cols];
        for (r, &s) in v.iter().enumerate() {
            for &(c, a) in self.row(r) {
                out[c] += a * s;
            }
        }
        out
    }

    /// The entries of `A Aᵀ` on and below the diagonal, by row: rows meet
    /// only where they share a column.
    fn gram(&self) -> Vec<Vec<(usize, f64)>> {
        let mut by_column: Vec<Vec<(usize, f64)>> = vec![Vec::new(); self.cols];
        for r in 0..self.rows() {
            for &(c, v) in self.row(r) {
                by_column[c].push((r, v));
            }
        }
        let mut gram: Vec<Vec<(usize, f64)>> = vec![Vec::new(); self.rows()];
        for column in &by_column {
            for (k, &(i, a)) in column.iter().enumerate() {
                for &(j, b) in &column[..=k] {
                    gram[i].push((j, a * b));
                }
            }
        }
        for row in &mut gram {
            row.sort_unstable_by_key(|&(j, _)| j);
            row.dedup_by(|later, kept| {
                let same = later.0 == kept.0;
                if same {
                    kept.1 += later.1;
                }
                same
            });
        }
        gram
    }
}

/// Solves `(A Aᵀ + shift I) y = b`. The rows are reordered by reverse
/// Cuthill-McKee, so the Cholesky factor stays within a narrow envelope:
/// the work grows with the rows times the envelope's width squared, not
/// with the rows cubed. `None` when the shifted matrix is not positive
/// definite.
pub fn solve_damped(a: &SparseRows, shift: f64, b: &[f64]) -> Option<Vec<f64>> {
    let n = a.rows();
    let gram = a.gram();
    let order = reverse_cuthill_mckee(&gram);
    let mut place = vec![0; n];
    for (k, &r) in order.iter().enumerate() {
        place[r] = k;
    }
    // The permuted lower triangle, each row as (first column, values up to the diagonal).
    let mut rows: Vec<(usize, Vec<f64>)> = (0..n).map(|k| (k, Vec::new())).collect();
    let mut entries: Vec<Vec<(usize, f64)>> = vec![Vec::new(); n];
    for (i, row) in gram.iter().enumerate() {
        for &(j, v) in row {
            let (p, q) = (place[i].max(place[j]), place[i].min(place[j]));
            entries[p].push((q, v));
        }
    }
    for (p, row) in entries.iter().enumerate() {
        let first = row.iter().map(|&(q, _)| q).min().unwrap_or(p);
        let mut values = vec![0.0; p - first + 1];
        for &(q, v) in row {
            values[q - first] += v;
        }
        values[p - first] += shift;
        rows[p] = (first, values);
    }
    // Cholesky in place: row p holds L[p][first..=p].
    for p in 0..n {
        let first = rows[p].0;
        for q in first..=p {
            let (fq, start) = (rows[q].0, first.max(rows[q].0));
            let mut sum = rows[p].1[q - first];
            for k in start..q {
                sum -= rows[p].1[k - first] * rows[q].1[k - fq];
            }
            if q == p {
                if sum <= 0.0 || !sum.is_finite() {
                    return None;
                }
                rows[p].1[p - first] = sum.sqrt();
            } else {
                rows[p].1[q - first] = sum / rows[q].1[q - fq];
            }
        }
    }
    let mut y: Vec<f64> = order.iter().map(|&r| b[r]).collect();
    for p in 0..n {
        let (first, values) = &rows[p];
        let sum: f64 = (*first..p).map(|k| values[k - first] * y[k]).sum();
        y[p] = (y[p] - sum) / values[p - first];
    }
    for p in (0..n).rev() {
        let (first, values) = &rows[p];
        y[p] /= values[p - first];
        let yp = y[p];
        for k in *first..p {
            y[k] -= values[k - first] * yp;
        }
    }
    let mut out = vec![0.0; n];
    for (k, &r) in order.iter().enumerate() {
        out[r] = y[k];
    }
    Some(out)
}

/// An order of a symmetric matrix's rows (given by their entries below the
/// diagonal) that keeps its nonzeros near the diagonal: breadth first from
/// a row of least degree, neighbours by degree, reversed.
fn reverse_cuthill_mckee(lower: &[Vec<(usize, f64)>]) -> Vec<usize> {
    let n = lower.len();
    let mut neighbours: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (i, row) in lower.iter().enumerate() {
        for &(j, _) in row {
            if i != j {
                neighbours[i].push(j);
                neighbours[j].push(i);
            }
        }
    }
    let degree: Vec<usize> = neighbours.iter().map(Vec::len).collect();
    for list in &mut neighbours {
        list.sort_unstable_by_key(|&j| (degree[j], j));
    }
    let mut by_degree: Vec<usize> = (0..n).collect();
    by_degree.sort_unstable_by_key(|&i| (degree[i], i));
    let (mut order, mut seen) = (Vec::with_capacity(n), vec![false; n]);
    for &start in &by_degree {
        if seen[start] {
            continue;
        }
        seen[start] = true;
        let mut next = order.len();
        order.push(start);
        while next < order.len() {
            let i = order[next];
            next += 1;
            for &j in &neighbours[i] {
                if !seen[j] {
                    seen[j] = true;
                    order.push(j);
                }
            }
        }
    }
    order.reverse();
    order
}

pub fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// An orthonormal basis of the rows added so far, by modified Gram-Schmidt
/// in their order: a row that adds nothing to the earlier ones is reported
/// with the earlier rows it is made of.
pub struct RowBasis {
    basis: Vec<Vec<f64>>,
    /// Each basis vector as a combination of the rows added.
    combinations: Vec<Vec<f64>>,
    added: usize,
    tolerance: f64,
}

/// What a row added to a [`RowBasis`] brings.
#[derive(Debug, PartialEq)]
pub enum Added {
    Independent,
    /// The row lies in the span of earlier rows: their indices, the ones
    /// that take part in making it.
    Dependent(Vec<usize>),
}

impl RowBasis {
    /// A row counts as dependent when less than `tolerance` of its length
    /// lies outside the earlier rows.
    pub fn new(tolerance: f64) -> Self {
        Self {
            basis: Vec::new(),
            combinations: Vec::new(),
            added: 0,
            tolerance,
        }
    }

    pub fn rank(&self) -> usize {
        self.basis.len()
    }

    pub fn add(&mut self, row: &[f64]) -> Added {
        let index = self.added;
        self.added += 1;
        let length = dot(row, row).sqrt();
        let mut rest = row.to_vec();
        let mut coefficients = Vec::with_capacity(self.basis.len());
        for q in &self.basis {
            let c = dot(q, &rest);
            for (r, &x) in rest.iter_mut().zip(q) {
                *r -= c * x;
            }
            coefficients.push(c);
        }
        let left = dot(&rest, &rest).sqrt();
        if left <= self.tolerance * length || length == 0.0 {
            // row = Σ c_j q_j, and q_j = Σ_k m_jk row_k.
            let mut made = vec![0.0; index];
            for (c, m) in coefficients.iter().zip(&self.combinations) {
                for (x, &y) in made.iter_mut().zip(m) {
                    *x += c * y;
                }
            }
            let scale = made.iter().fold(0.0, |a: f64, x| a.max(x.abs()));
            return Added::Dependent((0..index).filter(|&k| made[k].abs() > 1e-9 * scale).collect());
        }
        let mut combination = vec![0.0; index + 1];
        combination[index] = 1.0;
        for (c, m) in coefficients.iter().zip(&self.combinations) {
            for (x, &y) in combination.iter_mut().zip(m) {
                *x -= c * y;
            }
        }
        self.basis.push(rest.iter().map(|x| x / left).collect());
        self.combinations.push(combination.iter().map(|x| x / left).collect());
        Added::Independent
    }

    /// How much of the unit vector along column `col` the rows span, from
    /// 0 (none) to 1 (all of it).
    pub fn spans(&self, col: usize) -> f64 {
        self.basis.iter().map(|q| q[col] * q[col]).sum()
    }
}
