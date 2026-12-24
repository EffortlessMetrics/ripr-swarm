//! Ordinary `check --diff` projection of producer-owned Rust file-fact cache
//! stats (#4975). Verbose human stderr and `--json --verbose` only; default
//! JSON stays unchanged.

use crate::analysis::seam_cache::FileFactCacheStats;

/// One concise `-v` stderr line. `None` when the producer reported no cache work
/// (including explicit [`FileFactCacheStats::zero_work`]).
pub(crate) fn render_verbose_line(stats: &FileFactCacheStats) -> Option<String> {
    if !stats.did_work() {
        return None;
    }
    let recomputed = stats.misses.saturating_add(stats.corrupt_ignored);
    let mut line = format!(
        "rust file facts: {} reused, {} recomputed, {} stored",
        stats.hits, recomputed, stats.stores
    );
    match stats.corrupt_ignored {
        0 => {}
        1 => line.push_str("; 1 corrupt entry ignored"),
        count => line.push_str(&format!("; {count} corrupt entries ignored")),
    }
    if !stats.invalidated_files.is_empty() {
        line.push_str(&format!(
            "; {} content-invalidated",
            stats.invalidated_files.len()
        ));
    }
    Some(line)
}

/// Append additive verbose-only JSON fields for file-fact cache telemetry.
pub(crate) fn append_verbose_json_fields(out: &mut String, stats: Option<&FileFactCacheStats>) {
    use crate::output::json::field;

    out.push_str(",\n");
    match stats {
        None => {
            out.push_str("  \"file_fact_cache\": null,\n");
            field(out, 1, "file_fact_cache_limitation", "not_observed", false);
        }
        Some(stats) if !stats.did_work() => {
            out.push_str("  \"file_fact_cache\": null,\n");
            field(out, 1, "file_fact_cache_limitation", "zero_work", false);
        }
        Some(stats) => {
            let receipt = crate::analysis::file_fact_cache_receipt(stats);
            let serialized = serde_json::to_string(&receipt).unwrap_or_else(|error| {
                format!(
                    "{{\"serialization_error\":{}}}",
                    serde_json::Value::String(error.to_string())
                )
            });
            out.push_str("  \"file_fact_cache\": ");
            out.push_str(&serialized);
            out.push('\n');
        }
    }
}

#[cfg(test)]
mod tests;
