use crate::app::bench::report::{
    Limit, Machine, Measure, Value, append_history, history_cells, max, median, regressions,
};

fn measure(value: Value, limit: Limit) -> Measure {
    Measure {
        key: "k",
        name: "n",
        unit: "",
        value,
        limit,
        judged: true,
        watch: None,
        workload: None,
    }
}

#[test]
fn budgets_break_only_past_their_limit() {
    assert!(!measure(Value::Number(2.0), Limit::AtMost(2.0)).broken());
    assert!(measure(Value::Number(2.1), Limit::AtMost(2.0)).broken());
    assert!(!measure(Value::Number(0.95), Limit::AtLeast(0.95)).broken());
    assert!(measure(Value::Number(0.9), Limit::AtLeast(0.95)).broken());
    assert!(!measure(Value::Number(1e9), Limit::None).broken());
    assert!(!measure(Value::Unmeasured, Limit::AtMost(0.0)).broken());
}

/// A budget not judged here is past its limit without breaking it.
#[test]
fn a_budget_not_judged_here_breaks_nothing() {
    let over = Measure {
        judged: false,
        ..measure(Value::Number(2.1), Limit::AtMost(2.0))
    };
    assert!(over.past_limit());
    assert!(!over.broken());
}

#[test]
fn history_starts_with_a_header() {
    let measures = [measure(Value::Number(1.5), Limit::None)];
    let cells = history_cells(&[("commit", "abc".to_string())], &measures);
    assert_eq!(append_history("", &cells), "commit,k\nabc,1.500\n");
}

#[test]
fn history_keeps_old_rows_when_columns_change() {
    let old = "time,a,b\n1,10,20\n";
    let cells = [
        ("time", "2".to_string()),
        ("b", "21".to_string()),
        ("c", "31".to_string()),
    ];
    assert_eq!(
        append_history(old, &cells),
        "time,b,c,a\n1,20,,10\n2,21,31,\n"
    );
}

#[test]
fn median_and_max() {
    assert_eq!(median(&mut []), None);
    assert_eq!(median(&mut [3.0, 1.0, 2.0]), Some(2.0));
    assert_eq!(median(&mut [4.0, 1.0, 2.0, 3.0]), Some(2.5));
    assert_eq!(max(&[1.0, 5.0, 2.0]), Some(5.0));
    assert_eq!(max(&[]), None);
}

fn watched(value: f64) -> Measure {
    measure(Value::Number(value), Limit::None).watched(1.0)
}

const MACHINE: Machine = Machine {
    gpu: "gpu a",
    profile: "release",
    refresh_hz: 144.0,
};

/// A history of runs with `k` at the given values, on `gpu` at 144 Hz.
fn history(runs: &[(&str, f64)]) -> String {
    let mut out = "gpu,profile,refresh_hz,k
"
    .to_string();
    for (gpu, k) in runs {
        out.push_str(&format!(
            "{gpu},release,143.9,{k}
"
        ));
    }
    out
}

#[test]
fn a_watched_value_is_worse_past_its_factor_and_margin() {
    let earlier = history(&[("gpu a", 10.0), ("gpu a", 12.0), ("gpu a", 11.0)]);
    let (worse, runs) = regressions(&earlier, &MACHINE, &[watched(14.0)]);
    assert_eq!(runs, 3);
    assert_eq!(worse.len(), 1);
    assert_eq!(worse[0].baseline, 11.0);
    // Past the factor, not the margin; past the margin, not the factor.
    assert!(
        regressions(&earlier, &MACHINE, &[watched(11.9)])
            .0
            .is_empty()
    );
    let large = history(&[("gpu a", 100.0); 3]);
    assert!(
        regressions(&large, &MACHINE, &[watched(110.0)])
            .0
            .is_empty()
    );
    // Unwatched values are never worse.
    let unwatched = measure(Value::Number(99.0), Limit::None);
    assert!(regressions(&earlier, &MACHINE, &[unwatched]).0.is_empty());
}

#[test]
fn baselines_come_from_recent_runs_on_the_same_machine() {
    let mut runs = vec![("gpu b", 1.0); 5];
    runs.extend([("gpu a", 1.0); 2]);
    let (_, count) = regressions(&history(&runs), &MACHINE, &[watched(50.0)]);
    assert_eq!(count, 0, "two runs on gpu a are too few");
    // Only the last ten runs count: old low values do not.
    let mut runs = vec![("gpu a", 1.0); 20];
    runs.extend([("gpu a", 20.0); 10]);
    let (worse, count) = regressions(&history(&runs), &MACHINE, &[watched(21.0)]);
    assert_eq!(count, 10);
    assert!(worse.is_empty());
}

#[test]
fn a_value_is_compared_only_with_runs_of_the_same_work() {
    let mut out = "gpu,profile,refresh_hz,k,w\n".to_string();
    for (k, w) in [(1.0, "100.000"), (1.0, "100.000"), (1.0, "100.000"), (5.0, "200.000"), (5.0, "200.000")] {
        out.push_str(&format!("gpu a,release,144,{k},{w}\n"));
    }
    let work = |triangles: f64| Measure {
        key: "w",
        ..measure(Value::Number(triangles), Limit::None)
    };
    let slower = watched(5.0).of("w");
    let (worse, _) = regressions(&out, &MACHINE, &[slower, work(100.0)]);
    assert_eq!(worse.len(), 1, "against the runs of 100");
    let slower = watched(5.0).of("w");
    let (worse, _) = regressions(&out, &MACHINE, &[slower, work(200.0)]);
    assert!(worse.is_empty(), "two runs of 200 are no baseline");
    let slower = watched(5.0).of("w");
    out.push_str("gpu a,release,144,5,200.000\n");
    let (worse, _) = regressions(&out, &MACHINE, &[slower, work(200.0)]);
    assert!(worse.is_empty(), "against the runs of 200");
}
