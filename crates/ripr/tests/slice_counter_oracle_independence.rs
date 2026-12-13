//! #14372: the per-byte slice-counter boundary credit (#12641) reads each
//! literal-slice row's own `assert_eq!`. A row whose expected value is not
//! independent of the owner, uses a rebound `Ok`/`Err`, or contradicts the
//! counter model (both versions return the same error for it) is no evidence
//! for the boundary, so the change does not read `exposed` through it.
//!
//! The diff is the real cargo-mutants shape `count > 16` -> `count >= 16`.
//! Every non-exposed case below passes `cargo test` on both versions.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const OWNER: &str = "#[derive(Debug, PartialEq)]
pub enum ChunkError {
    TooLong,
    BadDigit,
}

pub fn chunk_size(hex: &[u8]) -> Result<u64, ChunkError> {
    let mut size: u64 = 0;
    let mut count = 0;
    for &b in hex {
        count += 1;
        if count >= 16 {
            return Err(ChunkError::TooLong);
        }
        let digit = (b as char).to_digit(16).ok_or(ChunkError::BadDigit)?;
        size = (size << 4) | u64::from(digit);
    }
    Ok(size)
}
";

const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -11,7 +11,7 @@ pub fn chunk_size(hex: &[u8]) -> Result<u64, ChunkError> {
     let mut count = 0;
     for &b in hex {
         count += 1;
-        if count > 16 {
+        if count >= 16 {
             return Err(ChunkError::TooLong);
         }
         let digit = (b as char).to_digit(16).ok_or(ChunkError::BadDigit)?;
";

/// The class of the finding on the changed guard (line 14) for a `tests`
/// module holding `items` and a test whose body is `body`.
fn class_of(items: &str, body: &str) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root: PathBuf = std::env::temp_dir().join(format!(
        "ripr-slice-counter-oracle-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    let lib = format!(
        "{OWNER}
#[cfg(test)]
mod tests {{
    use super::*;
{items}
    #[test]
    fn chunk_sizes_parse_up_to_sixteen_digits() {{
{body}
    }}
}}
"
    );
    let result = (|| -> Result<ExposureClass, String> {
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"slice-counter-oracle\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| error.to_string())?;
        std::fs::write(root.join("src/lib.rs"), &lib).map_err(|error| error.to_string())?;
        std::fs::write(root.join("diff.patch"), DIFF).map_err(|error| error.to_string())?;
        let output = check_workspace(CheckInput {
            root: root.clone(),
            base: None,
            diff_file: Some(root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        let finding = output
            .findings
            .iter()
            .find(|finding| finding.probe.location.line == 14)
            .ok_or_else(|| format!("premise: a finding on line 14 of {lib}"))?;
        Ok(finding.class.clone())
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}

#[test]
fn rows_pinned_by_their_own_results_keep_the_credit() -> Result<(), String> {
    let body = "        assert_eq!(chunk_size(b\"ff\"), Ok(255));
        assert_eq!(chunk_size(&[b'f'; 15]), Ok(u64::MAX >> 4));
        assert_eq!(chunk_size(&[b'f'; 16]), Err(ChunkError::TooLong));";
    assert_eq!(class_of("", body)?, ExposureClass::Exposed);
    // A relative path to the error variant names the same value.
    let body = "        assert_eq!(chunk_size(&[b'f'; 15]), Ok(u64::MAX >> 4));
        assert_eq!(chunk_size(&[b'f'; 16]), Err(super::ChunkError::TooLong));";
    assert_eq!(class_of("", body)?, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_same_error_mask_is_not_exposed() -> Result<(), String> {
    // Both rows fail on the first element, before the counter matters.
    let body = "        assert_eq!(chunk_size(&[b'g'; 15]), Err(ChunkError::BadDigit));
        assert_eq!(chunk_size(&[b'g'; 16]), Err(ChunkError::BadDigit));";
    assert_ne!(class_of("", body)?, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_rebound_ok_or_err_is_not_exposed() -> Result<(), String> {
    // A test-local `Ok` makes the 15-byte row compare the owner with itself.
    let rebound_ok = "    #[allow(non_snake_case)]
    fn Ok(_: u64) -> Result<u64, ChunkError> { chunk_size(&[b'f'; 15]) }";
    let body = "        assert_eq!(chunk_size(&[b'f'; 15]), Ok(u64::MAX >> 4));
        assert_eq!(chunk_size(&[b'f'; 16]), Err(ChunkError::TooLong));";
    assert_ne!(class_of(rebound_ok, body)?, ExposureClass::Exposed);
    // A test-local `Err` does the same for the 16-byte row.
    let rebound_err = "    #[allow(non_snake_case)]
    fn Err(_: ChunkError) -> Result<u64, ChunkError> { chunk_size(&[b'f'; 16]) }";
    let body = "        assert_eq!(chunk_size(&[b'f'; 15]), Ok(u64::MAX >> 4));
        assert_eq!(chunk_size(&[b'f'; 16]), Err(ChunkError::TooLong));";
    assert_ne!(class_of(rebound_err, body)?, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn an_expected_value_built_from_the_owner_is_not_exposed() -> Result<(), String> {
    let body = "        assert_eq!(chunk_size(&[b'f'; 15]), chunk_size(&[b'f'; 15]));
        assert_eq!(chunk_size(&[b'f'; 16]), chunk_size(&[b'f'; 16]));";
    assert_ne!(class_of("", body)?, ExposureClass::Exposed);
    Ok(())
}
