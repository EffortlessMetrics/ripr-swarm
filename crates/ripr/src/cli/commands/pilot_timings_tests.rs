#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "cli"))]
use super::*;

#[test]
fn the_table_lists_each_stage_in_order_with_its_item_count_and_a_total() {
    let mut timings = PilotTimings::start();
    timings.record_ms("load_change", 12, Some(3));
    timings.record_ms("inventory", 34_567, Some(4521));
    timings.record_ms("write_artifacts", 8, None);
    let text = timings.render();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 5, "{text}");
    assert!(lines[0].starts_with("ripr pilot: stage timings"), "{text}");
    assert_eq!(
        lines[1],
        "  load_change                           12 ms  items=3"
    );
    assert_eq!(
        lines[2],
        "  inventory                          34567 ms  items=4521"
    );
    assert_eq!(lines[3], "  write_artifacts                        8 ms");
    assert!(lines[4].starts_with("  total "), "{text}");
    assert!(lines[4].ends_with(" ms"), "{text}");
}

#[test]
fn the_json_sidecar_mirrors_the_table_stages_and_omits_absent_counts() -> Result<(), String> {
    let mut timings = PilotTimings::start();
    timings.record_ms("inventory", 34, Some(7));
    timings.record_ms("language_scan", 5, None);
    let value: serde_json::Value = serde_json::from_str(&timings.render_json())
        .map_err(|error| format!("sidecar is not JSON: {error}"))?;
    assert_eq!(value["schema_version"], 1);
    assert_eq!(value["kind"], "pilot_timings");
    assert_eq!(
        value["stages"],
        serde_json::json!([
            {"stage": "inventory", "elapsed_ms": 34, "items": 7},
            {"stage": "language_scan", "elapsed_ms": 5},
        ])
    );
    assert!(value["total_ms"].is_u64(), "{value}");
    Ok(())
}

#[test]
fn a_finished_run_reports_one_total_in_the_table_and_the_sidecar() -> Result<(), String> {
    let mut timings = PilotTimings::start();
    timings.record_ms("inventory", 1, None);
    timings.finish();
    std::thread::sleep(std::time::Duration::from_millis(15));
    let value: serde_json::Value = serde_json::from_str(&timings.render_json())
        .map_err(|error| format!("sidecar is not JSON: {error}"))?;
    let table = timings.render();
    let total_row = table.lines().last().ok_or("empty table")?;
    let table_total: u64 = total_row
        .split_whitespace()
        .nth(1)
        .and_then(|ms| ms.parse().ok())
        .ok_or_else(|| format!("no total in {total_row}"))?;
    assert_eq!(value["total_ms"].as_u64(), Some(table_total), "{table}");
    assert!(
        table_total < 15,
        "total was sampled after the sleep: {table}"
    );
    Ok(())
}

#[test]
fn inventory_phases_become_named_rows_and_ignore_everything_else() {
    let phase = |phase: &str, status: &str, ms: u64| RecordedLatencyPhase {
        phase: phase.to_string(),
        status: status.to_string(),
        duration: std::time::Duration::from_millis(ms),
    };
    let mut timings = PilotTimings::start();
    timings.record_inventory_phases(&[
        phase("collect_workspace_state", "ok", 5),
        phase("cold_compute", "start", 0),
        phase("inventory_seams", "ok peak_retained_seams=4", 7),
        phase("evidence_for_seams", "start_seams_4", 0),
        phase("evidence_for_seams", "ok", 30),
        phase("classify_seams", "ok", 2),
        phase("classify_seams", "ok", 3),
        phase("evidence_context_tests", "ok", 99),
        phase("total", "computed", 50),
    ]);
    let rows: Vec<(&str, u64)> = timings
        .stages
        .iter()
        .map(|stage| (stage.stage, stage.elapsed_ms))
        .collect();
    assert_eq!(
        rows,
        [
            ("inventory.collect_workspace", 5),
            ("inventory.seams", 7),
            ("inventory.evidence", 30),
            ("inventory.classify", 5),
        ]
    );
}

#[test]
fn a_recorded_span_measures_the_time_since_its_start() {
    let mut timings = PilotTimings::start();
    let since = Instant::now();
    std::thread::sleep(std::time::Duration::from_millis(20));
    timings.record("inventory", since, Some(1));
    assert!(timings.stages[0].elapsed_ms >= 20, "{}", timings.render());
}
