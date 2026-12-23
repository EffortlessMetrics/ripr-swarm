//! Compare retained native Cargo executions using a separately retained experiment request.
//! See docs/PERFORMANCE_GUARDS.md#local-cargo-edit-measurements.

#[path = "cargo_edit_report/input.rs"]
mod input;
#[path = "cargo_edit_report/record.rs"]
mod record;

use input::{Request, Sample, read_sample};
use serde_json::{Value, json};
use std::{collections::BTreeMap, env, path::Path, process::ExitCode};

fn compare(root: &Path, request: Request) -> Result<Value, String> {
    if request.schema != 1 || request.left.label == request.right.label {
        return Err("expected two distinct v1 samples".into());
    }
    let plan = input::plan(root, &request.plan_sha256)?;
    let left = read_sample(root, &plan, &request.plan_sha256, request.left)?;
    let right = read_sample(root, &plan, &request.plan_sha256, request.right)?;
    if left.argv != right.argv {
        return Err("different Cargo commands".into());
    }
    if left.units.keys().ne(right.units.keys()) {
        return Err("different observed package/target/profile/feature/output inventories".into());
    }
    Ok(json!({
        "schema": 1, "status":"compared", "context_sha256":request.plan_sha256,
        "argv":left.argv, "left":summary(&left), "right":summary(&right),
        "delta_right_minus_left": {
            "elapsed_seconds":right.wall-left.wall,
            "user_seconds":right.user.zip(left.user).map(|(r,l)|r-l), "system_seconds":right.system.zip(left.system).map(|(r,l)|r-l),
            "waited_maxrss_kib":right.rss.zip(left.rss).map(|(r,l)|r-l),
            "target_allocated_bytes":right.disk.zip(left.disk).map(|(r,l)|r-l),
        },
        "unit_identity_scope":"Cargo-emitted artifact fields in this checkout and target",
        "compiler_self_peak_bytes":null, "linker_self_peak_bytes":null,
        "hosted_runner_seconds":null, "transport_bytes":null
    }))
}

fn summary(s: &Sample) -> Value {
    let rebuilt: Vec<_> = s
        .units
        .values()
        .filter(|(fresh, _)| !fresh)
        .map(|(_, id)| id)
        .collect();
    let mut groups = BTreeMap::new();
    for (fresh, unit) in s.units.values() {
        let package = unit["package_id"].as_str().unwrap_or_default();
        let class = if package.starts_with("registry+") {
            "registry"
        } else if package.starts_with("path+") {
            "path"
        } else {
            "other"
        };
        let counts = groups.entry(class).or_insert([0usize; 2]);
        counts[usize::from(!fresh)] += 1;
    }
    let classes: BTreeMap<_, _> = groups
        .into_iter()
        .map(|(group, [fresh, rebuilt])| (group, json!({"fresh":fresh,"rebuilt":rebuilt})))
        .collect();
    json!({
        "units_by_package_source":classes, "target_posture":if s.label=="cold" {"empty_before_run"} else {"retained"},
        "label":s.label, "source":s.source, "fresh":s.units.len()-rebuilt.len(),
        "rebuilt":rebuilt, "elapsed_seconds":s.wall, "user_seconds":s.user, "system_seconds":s.system,
        "waited_maxrss_kib":s.rss, "target_allocated_bytes":s.disk, "timings_html_sha256":s.timings,
        "logical_executable_bytes":null
    })
}

fn run(args: &[String]) -> Result<Value, String> {
    match args {
        [op, dir, slots] if op == "init" => return record::init(Path::new(dir), Path::new(slots)),
        [op, dir, digest, label] if op == "record" => {
            return record::record(Path::new(dir), label, digest);
        }
        _ => (),
    }
    let [root, request] = args else {
        return Err("usage: cargo_edit_report CAPTURE_DIRECTORY TRUSTED_REQUEST.json".into());
    };
    let request: Request = serde_json::from_slice(&input::bounded(Path::new(request), 64 * 1024)?)
        .map_err(|e| format!("invalid comparison request: {e}"))?;
    compare(Path::new(root), request)
}

fn main() -> ExitCode {
    match run(&env::args().skip(1).collect::<Vec<_>>()) {
        Ok(report) => {
            println!("{report}");
            ExitCode::SUCCESS
        }
        Err(reason) => {
            println!(
                "{}",
                json!({"schema":1,"status":"unavailable","reason":reason})
            );
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
#[path = "cargo_edit_report/pair_tests.rs"]
mod pair_tests;
