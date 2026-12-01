//! Per-call cost of reading tool arguments: `serde_json::from_value` (the base) against
//! `serde_path_to_error::deserialize` (the tip), on argument shapes the MCP tools take.
//!
//! usage: argbench [iterations] — prints ns per read for each shape and side, median of 9 runs.

use std::hint::black_box;
use std::num::NonZeroU32;
use std::time::Instant;

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct Callers {
    name: String,
    #[serde(default)]
    path_prefix: Option<String>,
    #[serde(default)]
    line: Option<NonZeroU32>,
    #[serde(default)]
    languages: Option<Vec<String>>,
    #[serde(default)]
    hops: Option<NonZeroU32>,
    #[serde(default)]
    min_confidence: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct Region {
    file: String,
    #[serde(default)]
    start_line: Option<NonZeroU32>,
    #[serde(default)]
    end_line: Option<NonZeroU32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct Change {
    #[serde(default)]
    regions: Vec<Region>,
    #[serde(default)]
    diff: Option<String>,
    #[serde(default)]
    limit: Option<NonZeroU32>,
}

fn per_read<T: DeserializeOwned>(arguments: &Value, iterations: u32, tracked: bool) -> f64 {
    let start = Instant::now();
    for _ in 0..iterations {
        let value = black_box(arguments.clone());
        let read: T = if tracked {
            serde_path_to_error::deserialize(value).ok().expect("reads")
        } else {
            serde_json::from_value(value).ok().expect("reads")
        };
        black_box(read);
    }
    start.elapsed().as_nanos() as f64 / f64::from(iterations)
}

fn clone_only(arguments: &Value, iterations: u32) -> f64 {
    let start = Instant::now();
    for _ in 0..iterations {
        black_box(black_box(arguments).clone());
    }
    start.elapsed().as_nanos() as f64 / f64::from(iterations)
}

fn median(mut runs: Vec<f64>) -> f64 {
    runs.sort_by(f64::total_cmp);
    runs[runs.len() / 2]
}

fn shape<T: DeserializeOwned>(label: &str, arguments: &Value, iterations: u32) {
    let mut base = Vec::new();
    let mut tip = Vec::new();
    let mut clones = Vec::new();
    for round in 0..9 {
        if round % 2 == 0 {
            base.push(per_read::<T>(arguments, iterations, false));
            tip.push(per_read::<T>(arguments, iterations, true));
        } else {
            tip.push(per_read::<T>(arguments, iterations, true));
            base.push(per_read::<T>(arguments, iterations, false));
        }
        clones.push(clone_only(arguments, iterations));
    }
    let clone = median(clones);
    let (base, tip) = (median(base) - clone, median(tip) - clone);
    println!(
        "{label}\tbase_ns={base:.0}\ttip_ns={tip:.0}\tdelta_ns={:.0}\tratio={:.2}",
        tip - base,
        tip / base
    );
}

fn main() {
    let iterations: u32 = std::env::args().nth(1).map_or(200_000, |n| n.parse().expect("a count"));
    shape::<Callers>(
        "find_callers",
        &json!({"name": "Service::greet", "path_prefix": "pkg/", "hops": 2, "languages": ["go", "rust"],
                "min_confidence": "likely"}),
        iterations,
    );
    shape::<Change>(
        "impact_of_change_10_regions",
        &json!({"regions": (1..=10)
                    .map(|n| json!({"file": format!("pkg/f{n}.go"), "start_line": n, "end_line": n + 40}))
                    .collect::<Vec<_>>(), "limit": 5}),
        iterations,
    );
}
