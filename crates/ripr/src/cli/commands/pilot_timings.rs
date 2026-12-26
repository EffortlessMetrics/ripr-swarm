//! Wall time per stage of one `ripr pilot` run (#10727).
//!
//! The table is stderr-only and verbose-only. `pilot-summary.json`, the other
//! artifacts and stdout stay free of wall-clock values, so they remain
//! byte-identical across runs (RIPR-SPEC-0185).

use crate::analysis::resource_cost::RecordedLatencyPhase;
use std::time::Instant;

struct StageTiming {
    stage: &'static str,
    elapsed_ms: u64,
    items: Option<u64>,
}

pub(super) struct PilotTimings {
    started: Instant,
    stages: Vec<StageTiming>,
    /// Frozen by `finish`, so the table and the sidecar report one total.
    total_ms: Option<u64>,
}

impl PilotTimings {
    pub(super) fn start() -> Self {
        Self {
            started: Instant::now(),
            stages: Vec::new(),
            total_ms: None,
        }
    }

    /// Fix the wall-clock total once the last stage is recorded.
    pub(super) fn finish(&mut self) {
        self.total_ms = Some(millis(self.started));
    }

    fn total_ms(&self) -> u64 {
        self.total_ms.unwrap_or_else(|| millis(self.started))
    }

    /// Record `stage` as the time since `since`. `items` is the stage's own
    /// work count (files, seams) when it has one.
    pub(super) fn record(&mut self, stage: &'static str, since: Instant, items: Option<usize>) {
        self.push(stage, millis(since), items);
    }

    /// Record a stage another thread already measured.
    pub(super) fn record_ms(&mut self, stage: &'static str, elapsed_ms: u64, items: Option<usize>) {
        self.push(stage, elapsed_ms, items);
    }

    /// Add the inventory's own phases as rows beneath `inventory`. Only the
    /// phases named in `inventory_phase_row` that actually completed appear,
    /// so a cache hit shows its load and a cold run shows the compute steps.
    pub(super) fn record_inventory_phases(&mut self, phases: &[RecordedLatencyPhase]) {
        for phase in phases {
            if phase.status.starts_with("start") {
                continue;
            }
            let Some(row) = inventory_phase_row(&phase.phase) else {
                continue;
            };
            let elapsed_ms = u64::try_from(phase.duration.as_millis()).unwrap_or(u64::MAX);
            match self.stages.iter_mut().find(|stage| stage.stage == row) {
                Some(existing) => {
                    existing.elapsed_ms = existing.elapsed_ms.saturating_add(elapsed_ms);
                }
                None => self.push(row, elapsed_ms, None),
            }
        }
    }

    fn push(&mut self, stage: &'static str, elapsed_ms: u64, items: Option<usize>) {
        self.stages.push(StageTiming {
            stage,
            elapsed_ms,
            items: items.map(|items| u64::try_from(items).unwrap_or(u64::MAX)),
        });
    }

    /// The stage table. Stage names are static tokens and every other field
    /// is a number, so the text needs no terminal escaping.
    pub(super) fn render(&self) -> String {
        let mut out = String::from(
            "ripr pilot: stage timings (total is wall clock; rows need not sum to it)\n",
        );
        for stage in &self.stages {
            out.push_str(&format!("  {:<30} {:>9} ms", stage.stage, stage.elapsed_ms));
            if let Some(items) = stage.items {
                out.push_str(&format!("  items={items}"));
            }
            out.push('\n');
        }
        out.push_str(&format!("  {:<30} {:>9} ms\n", "total", self.total_ms()));
        out
    }
}

/// The inventory phases worth a row, under stable names. Anything else the
/// phase trace reports (per-file counters, serialization passes) stays on
/// the opt-in latency trace.
fn inventory_phase_row(phase: &str) -> Option<&'static str> {
    Some(match phase {
        "collect_workspace_state" => "inventory.collect_workspace",
        "cache_load" => "inventory.cache_load",
        "file_fact_cache" => "inventory.parse_index",
        "apply_oracle_policy" => "inventory.apply_oracle_policy",
        "inventory_seams" => "inventory.seams",
        "evidence_for_seams" => "inventory.evidence",
        "classify_seams" => "inventory.classify",
        "cache_store" => "inventory.cache_store",
        _ => return None,
    })
}

const TIMINGS_SCHEMA_VERSION: u32 = 1;

impl PilotTimings {
    /// The `pilot-timings.json` sidecar: the same stages, order and counts
    /// as `render`, for tools that should not parse the stderr table.
    pub(super) fn render_json(&self) -> String {
        let stages: Vec<serde_json::Value> = self
            .stages
            .iter()
            .map(|stage| {
                let mut row = serde_json::json!({
                    "stage": stage.stage,
                    "elapsed_ms": stage.elapsed_ms,
                });
                if let (Some(items), Some(object)) = (stage.items, row.as_object_mut()) {
                    object.insert("items".to_string(), serde_json::Value::from(items));
                }
                row
            })
            .collect();
        let document = serde_json::json!({
            "schema_version": TIMINGS_SCHEMA_VERSION,
            "kind": "pilot_timings",
            "stages": stages,
            "total_ms": self.total_ms(),
        });
        let mut rendered = document.to_string();
        rendered.push('\n');
        rendered
    }
}

fn millis(since: Instant) -> u64 {
    u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
#[path = "pilot_timings_tests.rs"]
mod tests;
