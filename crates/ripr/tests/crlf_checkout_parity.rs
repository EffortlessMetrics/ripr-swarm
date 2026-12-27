//! #14230: the same checkout reads the same on every platform. A Windows
//! checkout with `core.autocrlf` holds CRLF sources on disk while
//! `git diff` hands ripr LF lines. Each fixture here runs twice, once with LF
//! sources and once with every `.rs`, `.ts`, `.py` and `.toml` file in CRLF,
//! against the same LF diff, and must give the same classes and evidence with
//! no `\r` in any finding.
//!
//! Before the index read CRLF as LF, `invisible_change_equal_arguments_swapped_arms`
//! and `guard_operand_dropped_agreement` lost their baseline-agreement
//! withholding on CRLF (the base side rebuilt from the LF diff never matched
//! the CRLF current item) and read `exposed` / a credited infection, and
//! `boundary_gap_multiline_assert` carried `\r\n` inside its oracle text.
//!
//! The TypeScript and Python adapters read the same way. Before they did,
//! `typescript_typeof_guard_skipped_input` read `infection_unknown` on CRLF
//! (`reachable_unrevealed` on LF: the unentered-guard reading compared the
//! LF diff line with CRLF owner text), `typescript_switch_return_weak_oracle`
//! drifted the same way, and the Python fixtures carried `\r\n` inside their
//! oracle text. `python_dunder_truthiness_integer` guards the capped re-read
//! that compares a remembered LF source with the file on disk: a CRLF file is
//! longer on disk than its reading, and must still match.

use ripr::{CheckInput, Finding, Mode, OutputFormat, check_workspace};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const FIXTURES: &[&str] = &[
    "invisible_change_equal_arguments_swapped_arms",
    "guard_operand_dropped_agreement",
    "boundary_gap_multiline_assert",
    "decimal_field_observer_non_member_access",
];

/// Preview-language fixtures; they enable their language in the fixture's own
/// `ripr.toml`, which the CLI reads, so they run through the binary.
const PREVIEW_FIXTURES: &[&str] = &[
    "typescript_typeof_guard_skipped_input",
    "typescript_switch_return_weak_oracle",
    "python_sibling_raise_message_pattern_no_credit",
    "python_unresolved_fixture_limit",
    "python_dunder_truthiness_integer",
];

/// Extensions rewritten to CRLF in the CRLF copy. `toml` covers `ripr.toml`,
/// whose published `config_identity` must not move with the line ending.
const SOURCE_EXTENSIONS: &[&str] = &["rs", "ts", "py", "toml"];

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
        let is_source = path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| SOURCE_EXTENSIONS.contains(&extension));
        let bytes = if crlf && is_source {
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

/// Whether any source file under `dir` holds a `\r\n`.
fn holds_crlf_source(dir: &Path) -> Result<bool, String> {
    let entries = std::fs::read_dir(dir).map_err(|error| format!("read {dir:?}: {error}"))?;
    for entry in entries {
        let path = entry
            .map_err(|error| format!("read entry in {dir:?}: {error}"))?
            .path();
        if path.is_dir() {
            if holds_crlf_source(&path)? {
                return Ok(true);
            }
        } else if path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| SOURCE_EXTENSIONS.contains(&extension))
        {
            let bytes = std::fs::read(&path).map_err(|error| format!("read {path:?}: {error}"))?;
            if bytes.windows(2).any(|pair| pair == b"\r\n") {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

#[test]
fn crlf_sources_read_like_their_lf_checkout() -> Result<(), String> {
    for fixture in FIXTURES {
        let lf = TempCopy::create(fixture, false)?.findings()?;
        let crlf_copy = TempCopy::create(fixture, true)?;
        assert!(
            holds_crlf_source(&crlf_copy.root.join("input"))?,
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

/// Run the `ripr` binary in `dir` and return stdout; a nonzero exit fails.
fn ripr_in(dir: &Path, args: &[&str]) -> Result<String, String> {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(dir)
        // A private cache keeps the run off the user's cache directory.
        .env("RIPR_CACHE_DIR", dir.join("ripr-cache"))
        .args(args)
        .output()
        .map_err(|error| format!("spawn ripr {args:?}: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "ripr {args:?} exited {:?}: {}",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    String::from_utf8(output.stdout).map_err(|error| format!("ripr {args:?} stdout: {error}"))
}

/// `check --format json` for the copy, with the copy's directory name replaced
/// and the byte digests of on-disk files (which identify the CRLF bytes by
/// design) removed. The name is the only part of the path that differs between
/// copies. Unlike the whole path, it reads the same under Windows separators,
/// JSON escaping and a `\\?\` prefix.
fn check_json(copy: &TempCopy) -> Result<serde_json::Value, String> {
    let stdout = ripr_in(
        &copy.root,
        &[
            "check",
            "--root",
            "input",
            "--diff",
            "diff.patch",
            "--format",
            "json",
        ],
    )?;
    let name = copy
        .root
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| format!("{:?} has no directory name", copy.root))?;
    let stdout = stdout.replace(name, "<copy>");
    let mut report: serde_json::Value =
        serde_json::from_str(&stdout).map_err(|error| format!("check json: {error}"))?;
    drop_digests(&mut report);
    Ok(report)
}

fn drop_digests(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(map) => {
            map.remove("digest");
            map.values_mut().for_each(drop_digests);
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(drop_digests),
        _ => {}
    }
}

/// Whether this build holds the adapter for a preview fixture's language. A
/// build without it refuses the fixture's `ripr.toml`.
fn preview_language_is_built(fixture: &str) -> Result<bool, String> {
    match fixture.split_once('_') {
        Some(("typescript", _)) => Ok(cfg!(feature = "lang-typescript")),
        Some(("python", _)) => Ok(cfg!(feature = "lang-python")),
        _ => Err(format!("{fixture}: no preview language in the name")),
    }
}

#[test]
fn crlf_preview_language_reports_match_their_lf_checkout() -> Result<(), String> {
    for fixture in PREVIEW_FIXTURES {
        if !preview_language_is_built(fixture)? {
            continue;
        }
        let lf = check_json(&TempCopy::create(fixture, false)?)?;
        let crlf_copy = TempCopy::create(fixture, true)?;
        assert!(
            holds_crlf_source(&crlf_copy.root.join("input"))?,
            "{fixture}: the CRLF copy must hold CRLF bytes"
        );
        let crlf = check_json(&crlf_copy)?;
        assert!(
            lf["findings"]
                .as_array()
                .is_some_and(|found| !found.is_empty()),
            "{fixture}: the LF run must produce findings"
        );
        assert!(
            crlf["analysis_outcome"]["outcome"]["identity"]["config_identity"].is_string(),
            "{fixture}: the run must publish the loaded config's identity"
        );
        // The LF report holds no `\r`, so equality also rules out a leak.
        assert_eq!(lf, crlf, "{fixture}: CRLF checkout drifted");
    }
    Ok(())
}

/// The stub route and the stub write read the owner as the seam index does.
/// Before they did, every Rust field-construction finding in a CRLF
/// checkout lost its `stub_command` (the seam offset, taken from the LF
/// reading, landed elsewhere in the CRLF text and the stub refused with
/// `field_not_returned`). `--write` splices at the same place in the bytes
/// on disk: the CRLF and BOM+CRLF files end up as the LF file's result with
/// CRLF line endings, with no lone `\n` left behind.
#[test]
fn crlf_rust_owner_gets_the_same_stub_route_and_write() -> Result<(), String> {
    // Its only assertion is an `assert_ne!`, so the gap is open and check
    // still offers the stub (#19534 withholds it where no gap is left).
    const FIXTURE: &str = "inequality_struct_assertion_not_exact";
    let lf = TempCopy::create(FIXTURE, false)?;
    let crlf = TempCopy::create(FIXTURE, true)?;
    let lf_routes = check_json(&lf)?["finding_routes"].clone();
    assert!(
        lf_routes.to_string().contains("--kind field_construction"),
        "the LF run must route a field_construction stub: {lf_routes}"
    );
    assert_eq!(lf_routes, check_json(&crlf)?["finding_routes"]);

    let bom = TempCopy::create(FIXTURE, true)?;
    let bom_lib = bom.root.join("input/src/lib.rs");
    let mut with_bom = b"\xEF\xBB\xBF".to_vec();
    with_bom.extend(std::fs::read(&bom_lib).map_err(|error| format!("read {bom_lib:?}: {error}"))?);
    std::fs::write(&bom_lib, with_bom).map_err(|error| format!("write {bom_lib:?}: {error}"))?;

    let stub = [
        "agent",
        "stub",
        "--root",
        "input",
        "--at",
        "src/lib.rs:8",
        "--kind",
        "field_construction",
        "--write",
    ];
    let mut written = Vec::new();
    for copy in [&lf, &crlf, &bom] {
        let before = std::fs::read(copy.root.join("input/src/lib.rs"))
            .map_err(|error| format!("read lib.rs: {error}"))?;
        ripr_in(&copy.root, &stub)?;
        let after = std::fs::read(copy.root.join("input/src/lib.rs"))
            .map_err(|error| format!("read lib.rs: {error}"))?;
        assert_ne!(before, after, "--write must change the owner file");
        written.push(after);
    }
    let lf_crlf = String::from_utf8_lossy(&written[0]).replace('\n', "\r\n");
    assert_eq!(String::from_utf8_lossy(&written[1]), lf_crlf);
    assert_eq!(
        String::from_utf8_lossy(&written[2]),
        format!("\u{feff}{lf_crlf}")
    );
    Ok(())
}
