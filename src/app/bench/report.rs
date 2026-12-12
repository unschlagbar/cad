//! The budget run's results: each measured value against its budget
//! (`PLAN_EN.md` Section 2) and, for watched values, against the earlier runs
//! on the same GPU and refresh, printed and appended to `bench/history.csv`.

use std::fmt::Write;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value {
    Number(f64),
    /// Not available on this machine, such as memory outside Windows.
    Unmeasured,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Limit {
    /// Reported for reference only.
    None,
    AtMost(f64),
    AtLeast(f64),
}

pub struct Measure {
    /// The column in `bench/history.csv`.
    pub key: &'static str,
    pub name: &'static str,
    pub unit: &'static str,
    pub value: Value,
    pub limit: Limit,
    /// Whether a value past the limit breaks the budget here; else it is
    /// only shown, and watched for regressions if it is watched.
    pub judged: bool,
    /// Watched for regressions against earlier runs: how far, in `unit`, a
    /// value may rise over their median before it counts as worse.
    pub watch: Option<f64>,
    /// The column of the work the value depends on, such as the scene's
    /// triangles: only runs that did the same work are its baseline.
    pub workload: Option<&'static str>,
}

impl Measure {
    pub fn watched(self, margin: f64) -> Self {
        Self {
            watch: Some(margin),
            ..self
        }
    }

    /// A budget the graphics driver decides on Windows (memory, frame
    /// pacing): judged against its limit only elsewhere (`PLAN_M1.md`).
    pub fn driver_decided(self) -> Self {
        Self {
            judged: !cfg!(windows),
            ..self
        }
    }

    pub fn of(self, workload: &'static str) -> Self {
        Self {
            workload: Some(workload),
            ..self
        }
    }

    /// Whether the value breaks its budget: past its limit, where it is
    /// judged.
    pub fn broken(&self) -> bool {
        self.judged && self.past_limit()
    }

    /// Whether the value lies past its limit. A value that was not measured
    /// lies past none.
    pub fn past_limit(&self) -> bool {
        match (self.value, self.limit) {
            (Value::Number(value), Limit::AtMost(max)) => value > max,
            (Value::Number(value), Limit::AtLeast(min)) => value < min,
            _ => false,
        }
    }

    fn cell(&self) -> String {
        match self.value {
            Value::Number(value) => format!("{value:.3}"),
            Value::Unmeasured => String::new(),
        }
    }
}

/// The table printed at the end of the run.
pub fn table(measures: &[Measure]) -> String {
    let mut out = String::new();
    for m in measures {
        let value = match m.value {
            Value::Number(value) => format!("{} {}", number(value), m.unit),
            Value::Unmeasured => "not measured".to_string(),
        };
        let limit = match m.limit {
            Limit::None => String::new(),
            Limit::AtMost(max) => format!("<= {} {}", number(max), m.unit),
            Limit::AtLeast(min) => format!(">= {} {}", number(min), m.unit),
        };
        let status = match (m.broken(), m.limit, m.value) {
            (true, ..) => "BROKEN",
            (false, ..) if m.past_limit() => "over, not judged here",
            (false, Limit::None, _) | (false, _, Value::Unmeasured) => "",
            (false, ..) => "ok",
        };
        let _ = writeln!(out, "  {:<30} {value:>16}  {limit:<14} {status}", m.name);
    }
    out
}

/// Three significant digits, at most three decimals.
fn number(value: f64) -> String {
    let decimals = match value.abs() {
        v if v == 0.0 || v >= 100.0 => 0,
        v if v >= 10.0 => 1,
        v if v >= 1.0 => 2,
        _ => 3,
    };
    format!("{value:.decimals$}")
}

/// `history` with one row appended for `cells` (column, value). Rows written
/// before a column existed get an empty cell for it, so the file stays one
/// table while the run gains measures.
pub fn append_history(history: &str, cells: &[(&str, String)]) -> String {
    let mut lines = history.lines().filter(|line| !line.is_empty());
    let old_header: Vec<&str> = lines
        .next()
        .map(|h| h.split(',').collect())
        .unwrap_or_default();
    let mut header: Vec<&str> = cells.iter().map(|(column, _)| *column).collect();
    for column in &old_header {
        if !header.contains(column) {
            header.push(column);
        }
    }

    let mut out = header.join(",");
    out.push('\n');
    for line in lines {
        let fields: Vec<&str> = line.split(',').collect();
        let row: Vec<&str> = header
            .iter()
            .map(|column| {
                old_header
                    .iter()
                    .position(|c| c == column)
                    .and_then(|i| fields.get(i).copied())
                    .unwrap_or("")
            })
            .collect();
        out.push_str(&row.join(","));
        out.push('\n');
    }
    let row: Vec<&str> = header
        .iter()
        .map(|column| {
            cells
                .iter()
                .find(|(c, _)| c == column)
                .map_or("", |(_, cell)| cell.as_str())
        })
        .collect();
    out.push_str(&row.join(","));
    out.push('\n');
    out
}

/// The run's row: `context` (time, commit, ...) first, then every measure.
pub fn history_cells<'a>(
    context: &[(&'a str, String)],
    measures: &'a [Measure],
) -> Vec<(&'a str, String)> {
    context
        .iter()
        .cloned()
        .chain(measures.iter().map(|m| (m.key, m.cell())))
        .collect()
}

/// Earlier runs a watched value is compared with: the last of them on the
/// same GPU and refresh.
const BASELINE_RUNS: usize = 10;
/// Fewer earlier runs than this give no baseline.
const MIN_BASELINE_RUNS: usize = 3;
/// A watched value is worse when it rises past its baseline by this factor
/// and by its margin.
const WORSE_FACTOR: f64 = 1.15;

/// A watched value that got worse than the earlier runs.
#[derive(Debug, PartialEq)]
pub struct Regression {
    pub name: &'static str,
    pub unit: &'static str,
    pub value: f64,
    /// The median of the earlier runs.
    pub baseline: f64,
}

/// The run's machine and build, as `history` names them: rows match on
/// `gpu` and `profile`, and on `refresh_hz` within 1 Hz.
pub struct Machine<'a> {
    pub gpu: &'a str,
    pub profile: &'a str,
    pub refresh_hz: f64,
}

/// The watched measures that got worse than their median over the last runs
/// in `history` on `machine` that did the same work, and how many runs on
/// `machine` that was (0: no baseline).
pub fn regressions(
    history: &str,
    machine: &Machine,
    measures: &[Measure],
) -> (Vec<Regression>, usize) {
    let mut lines = history.lines().filter(|line| !line.is_empty());
    let header: Vec<&str> = lines
        .next()
        .map(|h| h.split(',').collect())
        .unwrap_or_default();
    let column = |name: &str| header.iter().position(|c| *c == name);
    let (Some(gpu), Some(profile), Some(refresh)) =
        (column("gpu"), column("profile"), column("refresh_hz"))
    else {
        return (Vec::new(), 0);
    };
    let rows: Vec<Vec<&str>> = lines
        .map(|line| line.split(',').collect::<Vec<_>>())
        .filter(|row| {
            let refresh_hz = row.get(refresh).and_then(|cell| cell.parse::<f64>().ok());
            row.get(gpu) == Some(&machine.gpu)
                && row.get(profile) == Some(&machine.profile)
                && refresh_hz.is_some_and(|hz| (hz - machine.refresh_hz).abs() < 1.0)
        })
        .collect();
    let count = rows.len().min(BASELINE_RUNS);
    if count < MIN_BASELINE_RUNS {
        return (Vec::new(), 0);
    }
    let worse = measures
        .iter()
        .filter_map(|m| {
            let (Value::Number(value), Some(margin)) = (m.value, m.watch) else {
                return None;
            };
            let i = column(m.key)?;
            let workload = match m.workload {
                Some(key) => Some((column(key)?, measures.iter().find(|w| w.key == key)?.cell())),
                None => None,
            };
            let same_work = |row: &&Vec<&str>| {
                workload.as_ref().is_none_or(|(w, cell)| row.get(*w) == Some(&cell.as_str()))
            };
            let runs: Vec<&Vec<&str>> = rows.iter().filter(same_work).collect();
            let runs = &runs[runs.len().saturating_sub(BASELINE_RUNS)..];
            if runs.len() < MIN_BASELINE_RUNS {
                return None;
            }
            let mut earlier: Vec<f64> = runs
                .iter()
                .filter_map(|row| row.get(i)?.parse().ok())
                .collect();
            let baseline = median(&mut earlier)?;
            (value > baseline * WORSE_FACTOR && value - baseline > margin).then_some(Regression {
                name: m.name,
                unit: m.unit,
                value,
                baseline,
            })
        })
        .collect();
    (worse, count)
}

/// The regressions as printed: each value against its baseline, or a line
/// that none got worse.
pub fn regression_table(worse: &[Regression]) -> String {
    if worse.is_empty() {
        return "  nothing got worse
"
        .to_string();
    }
    let mut out = String::new();
    for r in worse {
        let value = format!("{} {}", number(r.value), r.unit);
        let baseline = format!("was {} {}", number(r.baseline), r.unit);
        let _ = writeln!(out, "  {:<30} {value:>16}  {baseline:<14} WORSE", r.name);
    }
    out
}

/// The median of `values`, sorting them; `None` if empty.
pub fn median(values: &mut [f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    values.sort_by(f64::total_cmp);
    let mid = values.len() / 2;
    Some(if values.len() % 2 == 0 {
        (values[mid - 1] + values[mid]) / 2.0
    } else {
        values[mid]
    })
}

pub fn max(values: &[f64]) -> Option<f64> {
    values.iter().copied().reduce(f64::max)
}
