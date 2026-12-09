#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use super::*;
use crate::analysis::seam_cache::{FileFactCacheStats, FileFactStoreError, FileFactStoreStage};
use std::path::PathBuf;

#[test]
fn verbose_line_counts_corrupt_rebuilds_as_recomputed() -> Result<(), String> {
    let stats = FileFactCacheStats {
        corrupt_ignored: 1,
        stores: 1,
        ..FileFactCacheStats::default()
    };
    let line = render_verbose_line(&stats).ok_or("line")?;
    if !line.contains("0 reused, 1 recomputed") {
        return Err(format!("corrupt rebuild: {line}"));
    }
    Ok(())
}

#[test]
fn verbose_line_names_reused_and_recomputed() -> Result<(), String> {
    let cold = FileFactCacheStats {
        misses: 2,
        stores: 2,
        ..FileFactCacheStats::default()
    };
    let warm = FileFactCacheStats {
        hits: 2,
        ..FileFactCacheStats::default()
    };
    let cold_line = render_verbose_line(&cold).ok_or("cold line")?;
    let warm_line = render_verbose_line(&warm).ok_or("warm line")?;
    if !cold_line.contains("0 reused, 2 recomputed") {
        return Err(format!("cold: {cold_line}"));
    }
    if !warm_line.contains("2 reused, 0 recomputed") {
        return Err(format!("warm: {warm_line}"));
    }
    Ok(())
}

fn verbose_json(stats: Option<&FileFactCacheStats>) -> Result<serde_json::Value, String> {
    let mut out = String::from("{\n  \"tool\": \"ripr\"");
    append_verbose_json_fields(&mut out, stats);
    out.push('}');
    serde_json::from_str(&out).map_err(|error| format!("{error}:\n{out}"))
}

/// #14083 T5: a run with no cache receipt says why. `not_observed` (the
/// producer reported nothing) and `zero_work` (it reported, and did no
/// cache work) are different facts and must not collapse into one.
#[test]
fn verbose_json_names_why_the_cache_receipt_is_null() -> Result<(), String> {
    for (stats, limitation) in [
        (None, "not_observed"),
        (Some(FileFactCacheStats::zero_work()), "zero_work"),
    ] {
        let value = verbose_json(stats.as_ref())?;
        let object = value.as_object().ok_or("document is not an object")?;
        if object.get("file_fact_cache") != Some(&serde_json::Value::Null) {
            return Err(format!("{limitation}: file_fact_cache: {value}"));
        }
        if value["file_fact_cache_limitation"] != limitation {
            return Err(format!("{limitation}: limitation: {value}"));
        }
    }
    // A run that did cache work carries the receipt and no limitation.
    let worked = FileFactCacheStats {
        hits: 1,
        ..FileFactCacheStats::default()
    };
    let value = verbose_json(Some(&worked))?;
    if value["file_fact_cache"]["hits"] != 1 || value.get("file_fact_cache_limitation").is_some() {
        return Err(format!("worked: {value}"));
    }
    Ok(())
}

#[test]
fn verbose_line_is_silent_without_cache_work() {
    assert_eq!(render_verbose_line(&FileFactCacheStats::zero_work()), None);
}

#[test]
fn verbose_json_carries_receipt_and_store_failures() -> Result<(), String> {
    let mut stats = FileFactCacheStats {
        misses: 1,
        stores: 1,
        ..FileFactCacheStats::default()
    };
    stats.record_store_failure(
        PathBuf::from("src/lib.rs"),
        FileFactStoreError {
            stage: FileFactStoreStage::Write,
            message: "disk full".to_string(),
        },
    );
    let mut out = String::from("{\n  \"tool\": \"ripr\"\n");
    append_verbose_json_fields(&mut out, Some(&stats));
    out.push('}');
    let value: serde_json::Value = serde_json::from_str(&out).map_err(|error| error.to_string())?;
    if value["file_fact_cache"]["misses"] != 1 {
        return Err(format!("misses: {}", value["file_fact_cache"]["misses"]));
    }
    if value["file_fact_cache"]["store_errors"] != 1 {
        return Err(format!(
            "store_errors: {}",
            value["file_fact_cache"]["store_errors"]
        ));
    }
    Ok(())
}
