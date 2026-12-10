//! #14230: the same checkout reads the same on every platform. A Windows
//! checkout with `core.autocrlf` holds CRLF Rust sources on disk while
//! `git diff` hands ripr LF lines. Each fixture here runs twice, once with LF
//! sources and once with every `.rs` file rewritten to CRLF, against the same
//! LF diff, and must give the same classes and evidence with no `\r` in any
//! finding.
//!
//! Before the index read CRLF as LF, `invisible_change_equal_arguments_swapped_arms`
//! and `guard_operand_dropped_agreement` lost their baseline-agreement
//! withholding on CRLF (the base side rebuilt from the LF diff never matched
//! the CRLF current item) and read `exposed` / a credited infection, and
//! `boundary_gap_multiline_assert` carried `\r\n` inside its oracle text.

use ripr::{CheckInput, Finding, Mode, OutputFormat, check_workspace};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const FIXTURES: &[&str] = &[
    "invisible_change_equal_arguments_swapped_arms",
    "guard_operand_dropped_agreement",
    "boundary_gap_multiline_assert",
    "decimal_field_observer_non_member_access",
];

struct TempCopy {
    root: PathBuf,
}

impl TempCopy {
    fn create(fixture: &str, crlf: bool) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-crlf-parity-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let source = fixture_dir(fixture);
        copy_tree(&source.join("input"), &root.join("input"), crlf)?;
        std::fs::copy(source.join("diff.patch"), root.join("diff.patch"))
            .map_err(|error| format!("copy {fixture} diff failed: {error}"))?;
        Ok(Self { root })
    }

    fn findings(&self) -> Result<Vec<Finding>, String> {
        let output = check_workspace(CheckInput {
            root: self.root.join("input"),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Fast,
            format: OutputFormat::Json,
            ..CheckInput::default()
        })?;
        Ok(output.findings)
    }
}

impl Drop for TempCopy {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn fixture_dir(fixture: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(fixture)
}

fn copy_tree(from: &Path, to: &Path, crlf: bool) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|error| format!("create {to:?} failed: {error}"))?;
    let entries = std::fs::read_dir(from).map_err(|error| format!("read {from:?}: {error}"))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("read entry in {from:?}: {error}"))?;
        let path = entry.path();
        let target = to.join(entry.file_name());
        if path.is_dir() {
            copy_tree(&path, &target, crlf)?;
            continue;
        }
        let bytes = std::fs::read(&path).map_err(|error| format!("read {path:?}: {error}"))?;
        let is_rust = path.extension().is_some_and(|extension| extension == "rs");
        let bytes = if crlf && is_rust {
            let text = String::from_utf8(bytes).map_err(|error| format!("{path:?}: {error}"))?;
            text.replace("\r\n", "\n")
                .replace('\n', "\r\n")
                .into_bytes()
        } else {
            bytes
        };
        std::fs::write(&target, bytes).map_err(|error| format!("write {target:?}: {error}"))?;
    }
    Ok(())
}

/// Class, stage states, evidence and related tests (with their oracle text)
/// of each finding, in finding order: what
/// a reader or an agent acts on. Absolute paths are not included.
fn projection(findings: &[Finding]) -> Vec<String> {
    findings
        .iter()
        .map(|finding| {
            format!(
                "{} {:?} {:?} {:?} {:?} {:?}",
                finding.id,
                finding.class,
                finding.ripr,
                finding.evidence,
                finding.missing,
                finding.related_tests
            )
        })
        .collect()
}

#[test]
fn crlf_rust_sources_read_like_their_lf_checkout() -> Result<(), String> {
    for fixture in FIXTURES {
        let lf = TempCopy::create(fixture, false)?.findings()?;
        let crlf_copy = TempCopy::create(fixture, true)?;
        let written = std::fs::read(crlf_copy.root.join("input/src/lib.rs"))
            .map_err(|error| format!("{fixture}: read CRLF lib.rs: {error}"))?;
        assert!(
            written.windows(2).any(|pair| pair == b"\r\n"),
            "{fixture}: the CRLF copy must hold CRLF bytes"
        );
        let crlf = crlf_copy.findings()?;
        assert!(
            !lf.is_empty(),
            "{fixture}: the LF run must produce findings"
        );
        let lf_view = projection(&lf);
        let crlf_view = projection(&crlf);
        assert_eq!(lf_view, crlf_view, "{fixture}: CRLF checkout drifted");
        for line in &crlf_view {
            assert!(!line.contains('\r'), "{fixture}: `\\r` leaked: {line}");
        }
    }
    Ok(())
}
