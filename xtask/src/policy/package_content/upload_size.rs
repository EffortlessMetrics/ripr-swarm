//! Estimate the size of the `ripr` crate a merge would publish (#20334).
//!
//! crates.io refuses a `.crate` above 10 MiB, and only the publish rehearsal
//! measures the real archive; the merge queue does not run it. Between
//! 2026-12-09 and 2026-12-24 the crate grew from 8.4 MB to 10.3 MB without
//! any check noticing. This gate runs on every merge and builds the same
//! archive in memory: the files `cargo package --list` names, the `src`
//! Rust files after the publish-stage transform, in a gzip-compressed tar.
//!
//! It is an estimate, not the upload: Cargo also writes a normalized manifest
//! and a VCS record, which are small. The rehearsal stays the authority for
//! the exact byte count, and `release-readiness` warns from 1 MiB below the
//! limit, before this gate refuses a merge.

use std::collections::BTreeMap;
use std::io::Write as _;

use crate::reports::release::CRATES_IO_DEFAULT_MAX_UPLOAD_BYTES;

/// The package whose source the publish stage transforms.
pub(super) const SIZED_PACKAGE: &str = "ripr";

/// Room the budget keeps below the registry limit. It has to cover what the
/// estimate leaves out: on 2026-12-31 the crate `cargo package` wrote was
/// 29,475 bytes larger than the estimate (9,004,486 against 8,975,011). It was
/// 1 MiB until the merge queue grew to within 20 KB of that budget (#14198).
const BUDGET_HEADROOM_BYTES: u64 = 512 * 1024;

/// An estimate above this fails the gate.
pub(super) const PACKAGED_SIZE_BUDGET_BYTES: u64 =
    CRATES_IO_DEFAULT_MAX_UPLOAD_BYTES - BUDGET_HEADROOM_BYTES;

/// The compressed size of `members` as the publish stage would package them.
/// A `src` Rust file the transform refuses is an error: the stage would
/// refuse it too, so there is no archive to measure.
pub(super) fn estimated_crate_bytes(members: &BTreeMap<String, Vec<u8>>) -> Result<u64, String> {
    let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    let mut archive = tar::Builder::new(encoder);
    for (path, bytes) in members {
        let staged;
        let content: &[u8] = if path.starts_with("src/") && path.ends_with(".rs") {
            let text =
                std::str::from_utf8(bytes).map_err(|e| format!("{path} is not UTF-8: {e}"))?;
            staged = crate::publish_stage::publish_transform(text)
                .map_err(|e| format!("{path}: {e}"))?
                .text;
            staged.as_bytes()
        } else {
            bytes
        };
        let mut header = tar::Header::new_gnu();
        header.set_size(content.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        archive
            .append_data(&mut header, format!("{SIZED_PACKAGE}/{path}"), content)
            .map_err(|e| format!("cannot add {path} to the size estimate: {e}"))?;
    }
    let mut encoder = archive
        .into_inner()
        .map_err(|e| format!("cannot finish the size estimate archive: {e}"))?;
    encoder
        .flush()
        .map_err(|e| format!("cannot finish the size estimate archive: {e}"))?;
    let compressed = encoder
        .finish()
        .map_err(|e| format!("cannot finish the size estimate archive: {e}"))?;
    Ok(compressed.len() as u64)
}

/// The violation for an estimate above `budget`, naming the bytes.
pub(super) fn budget_violation(estimate: u64, budget: u64) -> Option<String> {
    (estimate > budget).then(|| {
        format!(
            "{SIZED_PACKAGE}: the published crate is estimated at {estimate} bytes, {} over the {budget}-byte budget (crates.io refuses an upload above {CRATES_IO_DEFAULT_MAX_UPLOAD_BYTES} bytes, and no higher limit is requested); shrink what `crates/ripr` packages before this merges, and confirm with `cargo xtask publish-dry-run`",
            estimate - budget
        )
    })
}

/// Measure `members` against the budget. A member set that cannot be
/// measured is a violation, never a pass.
pub(super) fn upload_size_violations(members: &BTreeMap<String, Vec<u8>>) -> Vec<String> {
    match estimated_crate_bytes(members) {
        Ok(estimate) => {
            println!(
                "estimated published {SIZED_PACKAGE} crate: {estimate} bytes (budget {PACKAGED_SIZE_BUDGET_BYTES}, crates.io limit {CRATES_IO_DEFAULT_MAX_UPLOAD_BYTES})"
            );
            budget_violation(estimate, PACKAGED_SIZE_BUDGET_BYTES)
                .into_iter()
                .collect()
        }
        Err(err) => vec![format!(
            "{SIZED_PACKAGE}: the published crate size cannot be estimated, so the upload budget was not checked: {err}"
        )],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn members(files: &[(&str, String)]) -> BTreeMap<String, Vec<u8>> {
        files
            .iter()
            .map(|(path, body)| ((*path).to_string(), body.clone().into_bytes()))
            .collect()
    }

    /// Text gzip cannot shrink much: every line differs.
    fn varied(prefix: &str, lines: usize) -> String {
        (0..lines)
            .map(|n| {
                format!(
                    "{prefix} {:x}\n",
                    (n as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15)
                )
            })
            .collect()
    }

    #[test]
    fn the_estimate_measures_the_staged_source_not_the_checkout() -> Result<(), String> {
        let code = "pub fn live() -> u8 {\n    1\n}\n".to_string();
        let commented = format!("{}{code}", varied("// note", 400));
        let plain = estimated_crate_bytes(&members(&[("src/lib.rs", code)]))?;
        let staged = estimated_crate_bytes(&members(&[("src/lib.rs", commented.clone())]))?;
        // The same comments outside `src/**.rs` are not transformed and count.
        let shipped = estimated_crate_bytes(&members(&[("examples/a.rs", commented)]))?;
        assert!(staged < plain + 64, "staged {staged} plain {plain}");
        assert!(shipped > plain + 1_000, "shipped {shipped} plain {plain}");
        Ok(())
    }

    #[test]
    fn an_estimate_over_the_budget_is_a_violation_naming_the_bytes() {
        assert_eq!(budget_violation(100, 100), None);
        let violation = budget_violation(101, 100).unwrap_or_default();
        assert!(violation.contains("estimated at 101 bytes, 1 over the 100-byte budget"));
    }

    #[test]
    fn the_budget_sits_below_the_registry_limit() {
        assert_eq!(CRATES_IO_DEFAULT_MAX_UPLOAD_BYTES, 10_485_760);
        assert_eq!(PACKAGED_SIZE_BUDGET_BYTES, 9_961_472);
    }

    #[test]
    fn source_the_stage_would_refuse_is_not_measured_as_a_pass() {
        let broken = members(&[("src/lib.rs", "fn broken( {\n".to_string())]);
        let violations = upload_size_violations(&broken);
        assert_eq!(violations.len(), 1);
        assert!(violations[0].contains("cannot be estimated"));
    }
}
