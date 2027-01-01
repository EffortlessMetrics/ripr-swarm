//! #8444 item 3: the CLI adapter's nearest-gap note is the first disclosure
//! warning, including a `predicate` family (the #8364 test is `return_value`
//! through `resolve_test_stub` only) and an off-line `--at` that then refuses.
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;
#[path = "common/printed_words.rs"]
mod printed_words;

struct Scratch(PathBuf);

impl Scratch {
    fn create(label: &str, source: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let parent = std::env::temp_dir();
        std::fs::create_dir_all(&parent).map_err(|error| error.to_string())?;
        let root = parent.join(format!(
            "ripr-agent-stub-at-disclosure-{label}-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        // #10683: CI sets TMPDIR inside the checkout, so a scratch root below
        // the enclosing work tree would trip the #15488 subdirectory-root
        // guard before the refusal under test. Its own repository makes the
        // scratch the exact Git top-level, so the guard stays quiet and the
        // product rule is unchanged.
        common::fixture_git::fixture_git_ok(&root, &["init", "-q"])
            .map_err(|error| format!("fixture git init: {error}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            format!("[package]\nname = \"{label}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"),
        )
        .map_err(|error| error.to_string())?;
        std::fs::write(root.join("src/lib.rs"), source).map_err(|error| error.to_string())?;
        Ok(Self(root))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn ripr_command() -> Command {
    Command::new(env!("CARGO_BIN_EXE_ripr"))
}

fn stub(root: &Path, at: &str, kind: Option<&str>, json: bool) -> Result<Output, String> {
    let mut command = ripr_command();
    command
        .args(["agent", "stub", "--root"])
        .arg(root)
        .args(["--at", at]);
    if let Some(kind) = kind {
        command.args(["--kind", kind]);
    }
    if json {
        command.arg("--json");
    }
    command
        .output()
        .map_err(|error| format!("spawn ripr agent stub: {error}"))
}

fn stub_write(root: &Path, at: &str, kind: Option<&str>, json: bool) -> Result<Output, String> {
    let mut command = ripr_command();
    command
        .args(["agent", "stub", "--root"])
        .arg(root)
        .args(["--at", at, "--write"]);
    if let Some(kind) = kind {
        command.args(["--kind", kind]);
    }
    if json {
        command.arg("--json");
    }
    command
        .output()
        .map_err(|error| format!("spawn ripr agent stub --write: {error}"))
}

fn stub_with(root: &Path, args: &[&str]) -> Result<Output, String> {
    ripr_command()
        .args(["agent", "stub", "--root"])
        .arg(root)
        .args(args)
        .output()
        .map_err(|error| format!("spawn ripr agent stub: {error}"))
}

fn split_refusal_envelope<'a>(
    stdout: &str,
    stderr: &'a str,
) -> Result<(serde_json::Value, &'a str), String> {
    if !stderr.starts_with("ripr: agent stub: ") {
        return Err(format!("the refusal prose must be on stderr: {stderr}"));
    }
    let envelope: serde_json::Value = serde_json::from_str(stdout)
        .map_err(|error| format!("the refusal envelope did not parse: {error}: {stdout}"))?;
    Ok((envelope, stderr))
}

fn note_names_substitution(note: &str, requested: &str, stubbed: &str) -> Result<(), String> {
    if note.contains(requested) && note.contains(stubbed) && note.contains("nearest") {
        Ok(())
    } else {
        Err(format!(
            "substitution note must name {requested} -> {stubbed} and nearest: {note}"
        ))
    }
}

/// #10716: after root/config admission, capability is decided from the selected
/// path before Rust seam analysis, independent of --kind, JSON, or a write.
/// Rust-looking contents under a non-Rust suffix must not bypass the gate.
#[test]
fn non_rust_paths_refuse_before_rust_analysis_and_never_write() -> Result<(), String> {
    const RUST_SOURCE: &str = "pub fn value(n: u32) -> bool {\n    n > 3\n}\n";
    let cases = [
        ("pricing.py", "Python", "def fee(n):\n    return n * 4\n"),
        (
            "src/pricing.ts",
            "TypeScript",
            "export function fee(n: number) { return n * 4; }\n",
        ),
        (
            "src/pricing.mjs",
            "JavaScript",
            "export function fee(n) { return n * 4; }\n",
        ),
        ("pricing.pm", "Perl", "sub fee { return $_[0] * 4; }\n1;\n"),
        ("src/pricing.rs.py", "Python", RUST_SOURCE),
        ("src/pricing.txt", "non-Rust", RUST_SOURCE),
    ];
    for (file, language, source) in cases {
        // An unrelated malformed Rust file must not turn a language refusal
        // into a Rust parse failure or require a successful Rust inventory.
        let unrelated = "pub fn unrelated(\n";
        let scratch = Scratch::create("non_rust_language", unrelated)?;
        let root = &scratch.0;
        // Configuration admission precedes stub resolution. Pin Rust so a
        // Python-shaped path cannot select an unavailable preview adapter in
        // the Rust-only build; the path still must receive a language refusal.
        let config = "[languages]\nenabled = [\"rust\"]\n";
        std::fs::write(root.join("ripr.toml"), config).map_err(|error| error.to_string())?;
        std::fs::write(root.join(file), source).map_err(|error| error.to_string())?;
        let at = format!("{file}:2");
        for kind in [None, Some("predicate")] {
            for write in [false, true] {
                for json in [true, false] {
                    let output = if write {
                        stub_write(root, &at, kind, json)?
                    } else {
                        stub(root, &at, kind, json)?
                    };
                    let stdout = String::from_utf8_lossy(&output.stdout);
                    let stderr = String::from_utf8_lossy(&output.stderr);
                    assert_eq!(output.status.code(), Some(3), "{file}: {stdout}{stderr}");
                    if json {
                        let document: serde_json::Value = serde_json::from_str(&stdout)
                            .map_err(|error| format!("{file}: refusal JSON: {error}: {stdout}"))?;
                        // This assertion is the old-behavior discriminator;
                        // schema movement alone cannot satisfy the test.
                        assert_eq!(
                            document["refusal"]["kind"], "unsupported_language",
                            "{file}: {document}"
                        );
                        assert_eq!(document["schema_version"], "0.5");
                        assert_eq!(document["kind"], "rust_test_stub");
                        assert_eq!(document["state"], "refused");
                        for field in ["seam_id", "owner", "grip_class", "classification"] {
                            assert!(document[field].is_null(), "{file}: {field}: {document}");
                        }
                        assert_eq!(document["warnings"], serde_json::json!([]));
                        let reason = document["refusal"]["reason"].as_str().ok_or_else(|| {
                            format!("{file}: refusal reason is absent: {document}")
                        })?;
                        assert!(
                            stderr.contains(reason),
                            "{file}: JSON and human reasons differ: {stderr}"
                        );
                    } else {
                        assert!(
                            stdout.is_empty(),
                            "{file}: human refusal wrote stdout: {stdout}"
                        );
                    }
                    for expected in [
                        file,
                        language,
                        "Rust files only",
                        "test file/node",
                        "verify command when available",
                        "ripr check --root",
                    ] {
                        assert!(
                            stderr.contains(expected),
                            "{file}: missing {expected:?}: {stderr}"
                        );
                    }
                    for false_cause in [
                        "no reported gap",
                        "did not parse cleanly",
                        "lexical fallback",
                        "ripr pilot",
                    ] {
                        assert!(
                            !stderr.contains(false_cause),
                            "{file}: false recovery/cause {false_cause:?}: {stderr}"
                        );
                    }
                    let manual = stderr
                        .find("Add or strengthen the test by hand")
                        .ok_or_else(|| format!("{file}: missing manual-test route: {stderr}"))?;
                    let native = stderr
                        .find("run the verify command or your repository's test command")
                        .ok_or_else(|| format!("{file}: missing native-test route: {stderr}"))?;
                    let refresh = stderr
                        .find("then rerun ")
                        .ok_or_else(|| format!("{file}: missing post-test refresh: {stderr}"))?;
                    assert!(
                        manual < native && native < refresh,
                        "{file}: recovery order: {stderr}"
                    );
                    assert_eq!(
                        std::fs::read_to_string(root.join(file))
                            .map_err(|error| error.to_string())?,
                        source
                    );
                    assert_eq!(
                        std::fs::read_to_string(root.join("src/lib.rs"))
                            .map_err(|error| error.to_string())?,
                        unrelated
                    );
                    assert_eq!(
                        std::fs::read_to_string(root.join("ripr.toml"))
                            .map_err(|error| error.to_string())?,
                        config
                    );
                    assert!(
                        !root.join("tests").exists(),
                        "{file}: unsupported write created a tests target"
                    );
                }
            }
        }
    }
    Ok(())
}

/// An unconfigured Python marker retains the existing adapter admission check.
/// Both feature sets execute this control; only their expected result differs.
#[test]
fn python_marker_without_config_keeps_feature_admission() -> Result<(), String> {
    let source = "pub fn value(n: u32) -> bool {\n    n > 3\n}\n";
    let scratch = Scratch::create("python_config_admission", source)?;
    let root = &scratch.0;
    // Make this fixture a config-discovery boundary, including when TMPDIR is
    // inside another repository, without creating or inheriting ripr.toml.
    let manifest =
        std::fs::read_to_string(root.join("Cargo.toml")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        format!("{manifest}\n[workspace]\n"),
    )
    .map_err(|error| error.to_string())?;
    let file = "src/pricing.rs.py";
    std::fs::write(root.join(file), source).map_err(|error| error.to_string())?;
    assert!(!root.join("ripr.toml").exists());

    let output = stub_write(root, "src/pricing.rs.py:2", None, true)?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    if cfg!(feature = "lang-python") {
        assert_eq!(output.status.code(), Some(3), "{stdout}{stderr}");
        let document: serde_json::Value = serde_json::from_str(&stdout)
            .map_err(|error| format!("Python capability refusal JSON: {error}: {stdout}"))?;
        assert_eq!(document["refusal"]["kind"], "unsupported_language");
    } else {
        assert_eq!(output.status.code(), Some(2), "{stdout}{stderr}");
        assert!(
            stdout.is_empty(),
            "configuration failure wrote stdout: {stdout}"
        );
        for expected in [
            "Python project markers were detected",
            "without Cargo feature `lang-python`",
            "[languages] enabled = [\"rust\"]",
        ] {
            assert!(stderr.contains(expected), "missing {expected:?}: {stderr}");
        }
    }
    for path in [file, "src/lib.rs"] {
        assert_eq!(
            std::fs::read_to_string(root.join(path)).map_err(|error| error.to_string())?,
            source
        );
    }
    assert!(!root.join("ripr.toml").exists());
    assert!(!root.join("tests").exists());
    Ok(())
}

/// A capability refusal must not mask malformed repository configuration.
#[test]
fn malformed_config_precedes_non_rust_stub_refusal() -> Result<(), String> {
    let rust_source = "pub fn value(n: u32) -> bool {\n    n > 3\n}\n";
    let python_source = "def fee(n):\n    return n * 4\n";
    let malformed_config = "[analysis\n";
    let scratch = Scratch::create("malformed_config_admission", rust_source)?;
    let root = &scratch.0;
    std::fs::write(root.join("pricing.py"), python_source).map_err(|error| error.to_string())?;
    std::fs::write(root.join("ripr.toml"), malformed_config).map_err(|error| error.to_string())?;

    let output = stub_write(root, "pricing.py:2", None, true)?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stdout}{stderr}");
    assert!(
        stdout.is_empty(),
        "configuration failure wrote stdout: {stdout}"
    );
    assert!(stderr.contains("ripr.toml"), "{stderr}");
    assert!(stderr.contains("Fix the error above"), "{stderr}");
    assert!(!stderr.contains("unsupported_language"), "{stderr}");
    for (path, expected) in [
        ("pricing.py", python_source),
        ("src/lib.rs", rust_source),
        ("ripr.toml", malformed_config),
    ] {
        assert_eq!(
            std::fs::read_to_string(root.join(path)).map_err(|error| error.to_string())?,
            expected
        );
    }
    assert!(!root.join("tests").exists());
    Ok(())
}

/// A blanket refusal or a check against source contents instead of path
/// capability must not erase the retained Rust success and failure routes.
#[test]
fn rust_paths_keep_ready_missing_and_malformed_results() -> Result<(), String> {
    let source = "pub fn value(n: u32) -> bool {\n    n > 3\n}\n";
    let scratch = Scratch::create("rust_language_control", source)?;
    let root = &scratch.0;
    for kind in [None, Some("predicate")] {
        let ready = stub(root, "src/lib.rs:2", kind, true)?;
        assert_eq!(ready.status.code(), Some(0), "{ready:?}");
        let document: serde_json::Value = serde_json::from_slice(&ready.stdout)
            .map_err(|error| format!("Rust ready document: {error}"))?;
        assert_eq!(document["state"], "ready");
        assert_eq!(document["written"], false);

        let missing = stub(root, "src/missing.rs:2", kind, true)?;
        assert_eq!(missing.status.code(), Some(3), "{missing:?}");
        let document: serde_json::Value = serde_json::from_slice(&missing.stdout)
            .map_err(|error| format!("Rust missing-selector document: {error}"))?;
        assert_eq!(document["refusal"]["kind"], "seam_not_found");
    }
    std::fs::write(root.join("src/broken.rs"), "pub fn broken(\n")
        .map_err(|error| error.to_string())?;
    for kind in [None, Some("predicate")] {
        let malformed = stub(root, "src/broken.rs:1", kind, true)?;
        assert_eq!(malformed.status.code(), Some(3), "{malformed:?}");
        let document: serde_json::Value = serde_json::from_slice(&malformed.stdout)
            .map_err(|error| format!("Rust malformed-source document: {error}"))?;
        assert_eq!(document["refusal"]["kind"], "seam_not_found");
        let stderr = String::from_utf8_lossy(&malformed.stderr);
        assert!(
            stderr.contains("did not parse cleanly as current-edition Rust"),
            "{stderr}"
        );
        assert!(!stderr.contains("unsupported_language"), "{stderr}");
    }
    assert_eq!(
        std::fs::read_to_string(root.join("src/lib.rs")).map_err(|error| error.to_string())?,
        source
    );
    Ok(())
}

/// #22726: `cargo test` compiles a file behind a default feature, so a test
/// written there runs. A feature outside the default set still refuses.
#[test]
fn a_file_behind_a_default_feature_gets_its_stub() -> Result<(), String> {
    for (default, expected) in [("text", true), ("other", false)] {
        let repo = Scratch::create(
            "behind_feature",
            "#[cfg(feature = \"text\")]\npub mod merge;\n",
        )?;
        let write = |path: &str, text: &str| {
            std::fs::write(repo.0.join(path), text).map_err(|error| error.to_string())
        };
        write(
            "Cargo.toml",
            &format!(
                "[package]\nname = \"behind_feature\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[features]\ndefault = [\"{default}\"]\ntext = []\nother = []\n"
            ),
        )?;
        write(
            "src/merge.rs",
            "pub fn covers(position: usize, end: usize) -> bool {\n    position < end\n}\n",
        )?;
        let output = stub(&repo.0, "src/merge.rs:2", None, false)?;
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            text.contains("covers_boundary_test"),
            expected,
            "default {default}: {text}"
        );
        assert_eq!(
            text.contains("(owner_unsupported)"),
            !expected,
            "default {default}: {text}"
        );
    }
    Ok(())
}

/// #17996 (#6689 item 7): the parse-failure diagnostic reads the path the seam
/// lookup scoped to. A raw `--at` spelling with a backslash separator names
/// `src/broken.rs` after scoping but no file under the root as written.
#[test]
fn parse_failure_diagnostic_reads_the_scoped_path() -> Result<(), String> {
    let scratch = Scratch::create(
        "scoped_parse_diagnostic",
        "pub fn value(n: u32) -> bool {\n    n > 3\n}\n",
    )?;
    let root = &scratch.0;
    std::fs::write(root.join("src/broken.rs"), "pub fn broken(\n")
        .map_err(|error| error.to_string())?;
    for at in ["src/broken.rs:1", "src\\broken.rs:1", "./src/broken.rs:1"] {
        let output = stub(root, at, None, false)?;
        assert_eq!(output.status.code(), Some(3), "{at}: {output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("did not parse cleanly as current-edition Rust"),
            "{at}: the diagnostic must read the scoped file: {stderr}"
        );
    }
    Ok(())
}

/// Same gripped-predicate fixture as the use-case test in `app/test_stub.rs`.
/// Line 2 is the comparison; line 3 is the closing brace.
const GRIPPED_PREDICATE: &str = "pub fn clamp_to(x: i32) -> i32 {\n    if x >= 100 { 0 } else { x }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn at_boundary_clamps() {\n        assert_eq!(clamp_to(100), 0);\n        assert_eq!(clamp_to(99), 99);\n        assert_eq!(clamp_to(500), 0);\n    }\n}\n";

const ASYNC_PREDICATE: &str =
    "pub async fn clamp_to(x: i32) -> i32 {\n    if x >= 100 { 0 } else { x }\n}\n";

/// Dropping `disclosure.warnings.insert(0, note)` would put the grip-class
/// omission first (or leave the note out). The #8364 test never sees this
/// vector.
#[test]
fn off_line_predicate_note_precedes_the_grip_class_warning() -> Result<(), String> {
    let scratch = Scratch::create("gripped-predicate", GRIPPED_PREDICATE)?;
    let json = stub_with(
        &scratch.0,
        &[
            "--at",
            "src/lib.rs:3",
            "--kind",
            "predicate",
            "--nearest",
            "--json",
        ],
    )?;
    let stdout = String::from_utf8_lossy(&json.stdout).to_string();
    let stderr = String::from_utf8_lossy(&json.stderr).to_string();
    if !json.status.success() {
        return Err(format!(
            "off-line predicate --at must stay ready: status={:?} stdout={stdout} stderr={stderr}",
            json.status.code()
        ));
    }
    let document: serde_json::Value = serde_json::from_str(&stdout)
        .map_err(|error| format!("ready stub JSON did not parse: {error}: {stdout}"))?;
    if document["state"] != "ready" {
        return Err(format!("expected state ready, got {document}"));
    }
    if document["grip_class"] != "strongly_gripped" {
        return Err(format!(
            "fixture must disclose the gripped class so both warnings exist: {document}"
        ));
    }
    let warnings = document["warnings"]
        .as_array()
        .ok_or_else(|| format!("warnings must be an array: {document}"))?;
    if warnings.len() < 2 {
        return Err(format!(
            "need the nearest-gap note and the grip omission, got {warnings:?}"
        ));
    }
    let note = warnings[0]
        .as_str()
        .ok_or_else(|| format!("warnings[0] must be the note string: {warnings:?}"))?;
    note_names_substitution(note, "src/lib.rs:3", "src/lib.rs:2")?;
    let grip = warnings[1]
        .as_str()
        .ok_or_else(|| format!("warnings[1] must be the grip omission: {warnings:?}"))?;
    if !grip.contains("strongly_gripped")
        || !grip.contains("existing tests already discriminate it")
        || grip.contains("configured off")
    {
        return Err(format!(
            "grip-class warning must name the real reason, not 'configured off': {grip}"
        ));
    }

    let human = stub_with(
        &scratch.0,
        &["--at", "src/lib.rs:3", "--kind", "predicate", "--nearest"],
    )?;
    let human_out = String::from_utf8_lossy(&human.stdout).to_string();
    if !human.status.success() {
        return Err(format!(
            "human off-line --at must stay ready: {}",
            String::from_utf8_lossy(&human.stderr)
        ));
    }
    let first = human_out
        .lines()
        .next()
        .ok_or_else(|| format!("human stub printed nothing: {human_out:?}"))?;
    note_names_substitution(first, "src/lib.rs:3", "src/lib.rs:2")
}

/// An off-line `--at` whose nearest gap then refuses still carries the
/// substitution note in the `--json` envelope on stdout (exit 3, prose on
/// stderr); `insert(0)` runs before the outcome match. A selector miss would leave `seam_id` null and `warnings` empty.
#[test]
fn off_line_at_that_refuses_keeps_the_note_first_in_json_warnings() -> Result<(), String> {
    let scratch = Scratch::create("async-predicate", ASYNC_PREDICATE)?;
    let json = stub_with(
        &scratch.0,
        &[
            "--at",
            "src/lib.rs:3",
            "--kind",
            "predicate",
            "--nearest",
            "--json",
        ],
    )?;
    let stdout = String::from_utf8_lossy(&json.stdout).to_string();
    let stderr = String::from_utf8_lossy(&json.stderr).to_string();
    if json.status.code() != Some(3) {
        return Err(format!(
            "substituted async owner must refuse with exit 3: status={:?} stdout={stdout} stderr={stderr}",
            json.status.code()
        ));
    }
    let (envelope, prose) = split_refusal_envelope(&stdout, &stderr)?;
    if envelope["state"] != "refused" {
        return Err(format!("expected refused envelope, got {envelope}"));
    }
    if envelope["refusal"]["kind"] != "owner_async" {
        return Err(format!(
            "nearest gap must refuse as owner_async, got {envelope}"
        ));
    }
    if envelope["seam_id"].is_null() {
        return Err(format!(
            "post-resolution refusal must keep the nearest seam id: {envelope}"
        ));
    }
    let warnings = envelope["warnings"]
        .as_array()
        .ok_or_else(|| format!("warnings must be an array: {envelope}"))?;
    let note = warnings
        .first()
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| format!("warnings[0] must be the substitution note: {warnings:?}"))?;
    note_names_substitution(note, "src/lib.rs:3", "src/lib.rs:2")?;
    if !prose.contains("owner_async") {
        return Err(format!("human tail must still name the refusal: {prose}"));
    }
    Ok(())
}

const OFF_LINE: &str = "pub fn clamp_to(x: i32) -> i32 {\n    if x >= 100 { 0 } else { x }\n}\n";

/// #11978: `--at` on a line with no gap must not hand over, or write, a stub
/// for another line. The refusal names both lines in typed fields, and only
/// `--nearest` accepts the other target.
#[test]
fn off_line_at_is_refused_as_no_gap_at_line_unless_nearest() -> Result<(), String> {
    let scratch = Scratch::create("no-gap-at-line", OFF_LINE)?;
    let root = &scratch.0;
    let base = ["--at", "src/lib.rs:3", "--kind", "predicate", "--write"];
    let read_lib =
        || std::fs::read_to_string(root.join("src/lib.rs")).map_err(|error| error.to_string());

    let json = stub_with(root, &[&base[..], &["--json"]].concat())?;
    assert_eq!(json.status.code(), Some(3), "{json:?}");
    let document: serde_json::Value =
        serde_json::from_slice(&json.stdout).map_err(|error| format!("refusal JSON: {error}"))?;
    assert_eq!(document["state"], "refused");
    assert_eq!(document["refusal"]["kind"], "no_gap_at_line");
    assert!(document["seam_id"].is_null(), "{document}");
    assert_eq!(document["at_target"]["file"], "src/lib.rs");
    assert_eq!(document["at_target"]["requested_line"], 3);
    assert_eq!(document["at_target"]["nearest_line"], 2);
    assert!(document["at_target"]["nearest_seam_id"].is_string());

    let human = stub_with(root, &base)?;
    assert_eq!(human.status.code(), Some(3), "{human:?}");
    assert!(human.stdout.is_empty(), "no stub text: {human:?}");
    let stderr = String::from_utf8_lossy(&human.stderr);
    for expected in [
        "ripr: agent stub: no_gap_at_line: src/lib.rs:3 ",
        "src/lib.rs:2 ",
        "--nearest",
        // `--kind` tries every seam of the kind, so it is not called a gap.
        "The nearest seam is in",
    ] {
        assert!(stderr.contains(expected), "missing {expected:?}: {stderr}");
    }
    // Control: without `--kind` only reported gaps are candidates.
    let unkinded = stub_with(root, &["--at", "src/lib.rs:3"])?;
    let unkinded = String::from_utf8_lossy(&unkinded.stderr);
    assert!(unkinded.contains("The nearest gap is in"), "{unkinded}");
    assert_eq!(read_lib()?, OFF_LINE, "a refusal must not write");

    let accepted = stub_with(root, &[&base[..], &["--nearest", "--json"]].concat())?;
    assert_eq!(accepted.status.code(), Some(0), "{accepted:?}");
    let document: serde_json::Value =
        serde_json::from_slice(&accepted.stdout).map_err(|error| format!("ready JSON: {error}"))?;
    assert_eq!(document["state"], "ready");
    assert_eq!(document["written"], true);
    assert_eq!(document["at_target"]["requested_line"], 3);
    assert_eq!(document["at_target"]["nearest_line"], 2);
    assert_ne!(read_lib()?, OFF_LINE);
    Ok(())
}

/// #11978: the refusal offers `--nearest` only when that rerun yields a stub.
/// Every command it does print is replayed.
#[test]
fn no_gap_at_line_offers_only_next_steps_that_work() -> Result<(), String> {
    let printed = |stderr: &str| -> Result<Vec<String>, String> {
        let command = stderr
            .split('`')
            .find(|part| part.starts_with("ripr "))
            .ok_or_else(|| format!("no printed command: {stderr}"))?;
        printed_words::printed_words(command)
    };
    let replay = |words: &[String]| {
        ripr_command()
            .args(&words[1..])
            .output()
            .map_err(|error| format!("replay {words:?}: {error}"))
    };

    let stubbable = Scratch::create("next-stubbable", OFF_LINE)?;
    let refused = stub(&stubbable.0, "src/lib.rs:3", Some("predicate"), false)?;
    let words = printed(&String::from_utf8_lossy(&refused.stderr))?;
    assert_eq!(words.last().map(String::as_str), Some("--nearest"));
    let replayed = replay(&words)?;
    assert_eq!(replayed.status.code(), Some(0), "{replayed:?}");

    let asynchronous = Scratch::create("next-async", ASYNC_PREDICATE)?;
    const LIB: &str = "pub fn discount(price: u32, qty: u32) -> u32 {\n    if qty > 10 { price * 10 / 100 } else { 0 }\n}\n";
    let weak = Scratch::create("weakoracle", LIB)?;
    std::fs::create_dir_all(weak.0.join("tests")).map_err(|error| error.to_string())?;
    std::fs::write(
        weak.0.join("tests/t.rs"),
        "use weakoracle::discount;\n#[test]\nfn t() {\n    assert!(discount(10, 10) > 0);\n}\n",
    )
    .map_err(|error| error.to_string())?;
    for (scratch, why) in [
        (&asynchronous, "owner_async"),
        (&weak, "Related test: tests/t.rs:3 t"),
    ] {
        let refused = stub(&scratch.0, "src/lib.rs:3", Some("predicate"), false)?;
        assert_eq!(refused.status.code(), Some(3), "{refused:?}");
        let stderr = String::from_utf8_lossy(&refused.stderr);
        assert!(
            stderr.contains("no_gap_at_line") && stderr.contains(why),
            "{stderr}"
        );
        let words = printed(&stderr)?;
        assert_eq!(words[1], "check", "{stderr}");
        assert!(!words.iter().any(|word| word == "--nearest"), "{stderr}");
        for args in [
            ["add", "-A"].as_slice(),
            &[
                "-c",
                "user.name=fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "commit",
                "-q",
                "-m",
                "fixture",
            ],
        ] {
            common::fixture_git::fixture_git_ok(&scratch.0, args)?;
        }
        let replayed = replay(&words)?;
        assert_eq!(replayed.status.code(), Some(0), "{replayed:?}");
    }
    Ok(())
}

/// #21814: `ripr check` and the stub command it prints name the same input,
/// and that input tells the old condition from the new one.
#[test]
fn check_and_its_stub_suggest_an_input_that_tells_old_from_new() -> Result<(), String> {
    let returns =
        |condition: &str| format!("pub fn grade(value: i64) -> bool {{\n    {condition}\n}}\n");
    let guard = "pub fn grade(value: i64) -> i64 {\n    if value < 0 {\n        return 0;\n    }\n    value * 2\n}\n";
    let plain = "pub fn grade(value: i64) -> i64 {\n    value * 2\n}\n";
    let cases = [
        (
            "moved",
            returns("10 <= value"),
            returns("11 <= value"),
            "value = 10",
            if cfg!(windows) {
                " --was \"10 <= value\""
            } else {
                " --was '10 <= value'"
            },
        ),
        (
            "operator",
            returns("value > 10"),
            returns("value >= 10"),
            "value = 10",
            "",
        ),
        (
            "guard",
            plain.to_string(),
            guard.to_string(),
            "value = -1",
            " --was false",
        ),
    ];
    for (label, old, new, input, was) in cases {
        let scratch = Scratch::create(label, &old)?;
        let root = &scratch.0;
        let commit = [
            "-c",
            "user.name=ripr",
            "-c",
            "user.email=ripr@example.invalid",
            "commit",
            "-q",
            "-m",
            "old",
        ];
        for args in [&["add", "-A"][..], &commit] {
            common::fixture_git::fixture_git_ok(root, args)?;
        }
        std::fs::write(root.join("src/lib.rs"), &new).map_err(|error| error.to_string())?;
        let check = ripr_command()
            .args(["check", "--root"])
            .arg(root)
            .output()
            .map_err(|error| format!("spawn ripr check: {error}"))?;
        let check = String::from_utf8_lossy(&check.stdout).into_owned();
        let line = format!("Inputs from the changed code: {input}\n");
        let ending = format!(" --at src/lib.rs:2 --kind predicate{was}\n");
        assert!(
            check.contains(&line) && check.contains(&ending),
            "{label}: {check}"
        );
        let mut command = ripr_command();
        command.args(["agent", "stub", "--root"]).arg(root).args([
            "--at",
            "src/lib.rs:2",
            "--kind",
            "predicate",
        ]);
        if let Some(was) = was.strip_prefix(" --was ") {
            command.args(["--was", was.trim_matches(['\'', '"'])]);
        }
        let stub = command
            .output()
            .map_err(|error| format!("spawn ripr agent stub: {error}"))?;
        let stub = String::from_utf8_lossy(&stub.stdout).into_owned();
        assert!(stub.contains(&line), "{label}: {stub}");
        // Without the old condition the stub says what it does not know.
        assert_eq!(
            stub.contains("sit on the new condition's boundary"),
            was.is_empty(),
            "{label}: {stub}"
        );
    }
    Ok(())
}

/// The preview under `--nearest` repeats the flag in its `Write it:` command,
/// and a multi-line condition that contains the named line is that line's own
/// gap, not another target.
#[test]
fn nearest_write_command_and_a_containing_condition() -> Result<(), String> {
    let scratch = Scratch::create("nearest-replay", OFF_LINE)?;
    let preview = stub_with(
        &scratch.0,
        &["--at", "src/lib.rs:3", "--kind", "predicate", "--nearest"],
    )?;
    let stdout = String::from_utf8_lossy(&preview.stdout);
    let write = stdout
        .lines()
        .find_map(|line| line.strip_prefix("Write it: "))
        .ok_or_else(|| format!("no write command: {stdout}"))?;
    assert!(write.ends_with(" --write --nearest"), "{write}");

    const MULTI: &str = "pub fn both(a: u32, b: bool) -> u32 {\n    if a > 10\n        && b\n    {\n        1\n    } else {\n        2\n    }\n}\n";
    let multi = Scratch::create("containing-condition", MULTI)?;
    let contained = stub_with(
        &multi.0,
        &["--at", "src/lib.rs:3", "--kind", "predicate", "--json"],
    )?;
    let document: serde_json::Value = serde_json::from_slice(&contained.stdout)
        .map_err(|error| format!("containing JSON: {error}: {contained:?}"))?;
    assert_ne!(document["refusal"]["kind"], "no_gap_at_line", "{document}");
    assert!(document["at_target"].is_null(), "{document}");
    assert!(document["seam_id"].is_string(), "{document}");
    Ok(())
}

/// An open-gap seam owns the stub ripr writes; the stub's own seam is then
/// not `strongly_gripped` but `propagation_unknown`, because the stub's
/// expected value is still an unfilled `todo!()` and pins nothing (#14810).
/// #8891: the second `--write`
/// must report the existing stub ("already written", with the run command)
/// instead of suffixing a `_2` duplicate, and its disclosure must name the
/// real reason (the seam is exposed) rather than claiming it is "configured
/// off".
#[test]
fn second_write_reports_already_written_instead_of_a_duplicate() -> Result<(), String> {
    const OPEN_GAP: &str =
        "pub fn clamp_to(x: i32) -> i32 {\n    if x >= 100 { 0 } else { x }\n}\n";
    let scratch = Scratch::create("rewrite-clarity", OPEN_GAP)?;
    let root = &scratch.0;

    let first = stub_write(root, "src/lib.rs:2", Some("predicate"), false)?;
    if !first.status.success() {
        return Err(format!(
            "first --write must succeed: {}",
            String::from_utf8_lossy(&first.stderr)
        ));
    }

    let second = stub_write(root, "src/lib.rs:2", Some("predicate"), false)?;
    let stdout = String::from_utf8_lossy(&second.stdout).to_string();
    let stderr = String::from_utf8_lossy(&second.stderr).to_string();
    if !second.status.success() {
        return Err(format!("second --write must stay exit 0: {stderr}"));
    }
    if !stdout.contains("Stub already written at") {
        return Err(format!(
            "second --write must report the existing stub: {stdout}"
        ));
    }
    if stdout.contains("Wrote test stub") || stdout.contains("_2") {
        return Err(format!(
            "second --write must not write or name a `_2` duplicate: {stdout}"
        ));
    }
    if !stdout.contains("Run it:") {
        return Err(format!(
            "the already-written report must still carry the run command: {stdout}"
        ));
    }
    if stdout.contains("configured off") {
        return Err(format!(
            "nothing was configured off; the disclosure must name the real reason: {stdout}"
        ));
    }
    // #14810: the stub's expected value is an unfilled `todo!()`, so the seam
    // it writes is not strongly gripped. Reverting the placeholder lowering
    // flips this class and must turn this test red.
    if stdout.contains("strongly_gripped") {
        return Err(format!(
            "the stub's own seam pins nothing, so it must not read strongly_gripped: {stdout}"
        ));
    }
    let written = std::fs::read_to_string(root.join("src/lib.rs"))
        .map_err(|error| format!("read back the written file: {error}"))?;
    let occurrences = written.matches("fn clamp_to_boundary_test(").count();
    if occurrences != 1 || written.contains("_2(") {
        return Err(format!(
            "the file must hold exactly one base-named stub, no `_2` duplicate:\n{written}"
        ));
    }

    // The JSON document reports the same state for machine consumers.
    let json = stub_write(root, "src/lib.rs:2", Some("predicate"), true)?;
    let document: serde_json::Value = serde_json::from_slice(&json.stdout)
        .map_err(|error| format!("ready stub JSON did not parse: {error}"))?;
    if document["state"] != "ready"
        || document["already_present"] != true
        || document["written"] != false
    {
        return Err(format!(
            "the second write document must be ready, already present, not rewritten: {document}"
        ));
    }
    // #14810: the stub's expected value is an unfilled `todo!()`, so the seam
    // it writes is not strongly gripped. Reverting the placeholder lowering
    // flips this class and must turn this test red.
    if document["grip_class"] != "propagation_unknown" {
        return Err(format!(
            "the stub's own seam must read propagation_unknown, not a strong grip: {document}"
        ));
    }
    if document["warnings"] != serde_json::json!([]) {
        return Err(format!(
            "a propagation_unknown seam omits nothing, so warnings must be empty: {document}"
        ));
    }
    Ok(())
}

/// #10683: a related test already reaches the changed boundary and its
/// assertion is a weak check. `agent stub` must not write a second skeleton
/// test with `todo!()` placeholders and `repair` must not ask for a new
/// boundary test or print producer-internal evidence names; both reuse
/// `check`'s wording and point at the existing test. The control (same crate
/// without the test) keeps the skeleton.
#[test]
fn weak_oracle_boundary_points_at_the_existing_test_instead_of_a_new_one() -> Result<(), String> {
    const LIB: &str = "pub fn discount(price: u32, qty: u32) -> u32 {\n    if qty > 10 { price * 10 / 100 } else { 0 }\n}\n";
    const WEAK_TEST: &str =
        "use weakoracle::discount;\n#[test]\nfn t() {\n    assert!(discount(10, 10) > 0);\n}\n";
    let scratch = Scratch::create("weakoracle", LIB)?;
    let control = Scratch::create("weakoracle", LIB)?;
    std::fs::create_dir_all(scratch.0.join("tests")).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("tests/t.rs"), WEAK_TEST).map_err(|error| error.to_string())?;

    let wording = "write it as an exact-value assertion ripr can credit, for example assert_eq!(result, expected)";
    let pointer = "Related test: tests/t.rs:3 t";

    let human = stub(&scratch.0, "src/lib.rs:2", Some("predicate"), false)?;
    let stdout = String::from_utf8_lossy(&human.stdout).to_string();
    let stderr = String::from_utf8_lossy(&human.stderr).to_string();
    if human.status.code() != Some(3)
        || !stderr.contains(wording)
        || !stderr.contains(pointer)
        || stdout.contains("todo!")
    {
        return Err(format!(
            "weak-oracle stub must refuse with check's wording and the test, no skeleton: status={:?} stdout={stdout} stderr={stderr}",
            human.status.code()
        ));
    }

    let json = stub(&scratch.0, "src/lib.rs:2", Some("predicate"), true)?;
    let envelope: serde_json::Value = serde_json::from_slice(&json.stdout)
        .map_err(|error| format!("refusal envelope did not parse: {error}"))?;
    if envelope["state"] != "refused" || envelope["refusal"]["kind"] != "existing_test_weak_oracle"
    {
        return Err(format!("expected the weak-oracle refusal: {envelope}"));
    }

    let repair = ripr_command()
        .args(["repair", "--root"])
        .arg(&scratch.0)
        .output()
        .map_err(|error| format!("spawn ripr repair: {error}"))?;
    let repair_err = String::from_utf8_lossy(&repair.stderr).to_string();
    if !repair_err.contains(wording)
        || !repair_err.contains(pointer)
        || repair_err.contains("producer-owned")
        || repair_err.contains("write the boundary test")
    {
        return Err(format!(
            "repair must reuse check's wording and name the test: {repair_err}"
        ));
    }
    if repair.status.success() {
        return Err("repair eligibility must stay fail-closed for this seam".to_string());
    }

    // Control: no related test, so the boundary test is the right ask.
    let ready = stub(&control.0, "src/lib.rs:2", Some("predicate"), false)?;
    if !ready.status.success() || !String::from_utf8_lossy(&ready.stdout).contains("todo!") {
        return Err("the no-test control must keep the skeleton".to_string());
    }
    Ok(())
}

/// #10683 / activation aggregates boundary values across related tests: when
/// one test supplies the boundary input without an assertion and another
/// carries only a weak relational check, the weak test is not provably the
/// boundary observer, so neither `agent stub` nor `repair` may name it.
#[test]
fn weak_oracle_pointer_is_withheld_when_the_boundary_input_may_come_from_another_test()
-> Result<(), String> {
    const LIB: &str = "pub fn discount(price: u32, qty: u32) -> u32 {\n    if qty > 10 { price * 10 / 100 } else { 0 }\n}\n";
    const TESTS: &str = "use twotests::discount;\n#[test]\nfn near() {\n    assert!(discount(10, 9) < 1);\n}\n#[test]\nfn at_boundary() {\n    discount(10, 10);\n}\n";
    let scratch = Scratch::create("twotests", LIB)?;
    std::fs::create_dir_all(scratch.0.join("tests")).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("tests/t.rs"), TESTS).map_err(|error| error.to_string())?;

    let json = stub(&scratch.0, "src/lib.rs:2", Some("predicate"), true)?;
    let envelope: serde_json::Value = serde_json::from_slice(&json.stdout)
        .map_err(|error| format!("stub stdout did not parse: {error}"))?;
    if envelope["refusal"]["kind"] == "existing_test_weak_oracle"
        || envelope.to_string().contains("Related test:")
    {
        return Err(format!("the weak test must not be named: {envelope}"));
    }
    let repair = ripr_command()
        .args(["repair", "--root"])
        .arg(&scratch.0)
        .output()
        .map_err(|error| format!("spawn ripr repair: {error}"))?;
    let repair_err = String::from_utf8_lossy(&repair.stderr).to_string();
    if repair_err.contains("Related test:") {
        return Err(format!("repair must not name a test: {repair_err}"));
    }
    Ok(())
}

/// #21814: with the old condition named, the stub suggests an input that
/// tells it from the new one, and the command it prints keeps the condition.
#[test]
fn a_stated_old_condition_moves_the_suggested_input() -> Result<(), String> {
    let source = "pub fn grade(value: i64) -> bool {\n    11 <= value\n}\n";
    let scratch = Scratch::create("stated", source)?;
    for (was, input) in [
        (None, "value = 11"),
        (Some("10 <= value"), "value = 10"),
        (Some("12 <= value"), "value = 11"),
    ] {
        let mut command = ripr_command();
        command
            .args(["agent", "stub", "--root"])
            .arg(&scratch.0)
            .args(["--at", "src/lib.rs:2", "--kind", "predicate"]);
        if let Some(was) = was {
            command.args(["--was", was]);
        }
        let output = command
            .output()
            .map_err(|error| format!("spawn ripr agent stub: {error}"))?;
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        let line = format!("Inputs from the changed code: {input}\n");
        assert!(text.contains(&line), "{was:?}: {text}");
        assert_eq!(
            text.contains("--kind predicate --was "),
            was.is_some(),
            "{was:?}: {text}"
        );
    }
    Ok(())
}

#[test]
fn a_bare_location_keeps_the_refusal_of_its_own_condition() -> Result<(), String> {
    let source = "pub fn owner(x: i64) -> i64 {\n    if x >= 10 {\n        return 1;\n    }\n    if x < 100 {\n        return 2;\n    }\n    3\n}\n";
    let scratch = Scratch::create("bare", source)?;
    // Line 8 is a return value, and the stub for it says that `--was` is unused.
    for (at, said) in [(2, "same_condition"), (8, "this gap is not a condition")] {
        let mut command = ripr_command();
        command.args(["agent", "stub", "--was", "x > 9", "--root"]);
        command.arg(&scratch.0).arg(format!("--at=src/lib.rs:{at}"));
        let output = command.output();
        let output = output.map_err(|error| format!("spawn ripr agent stub: {error}"))?;
        let text = format!("{output:?}");
        assert!(text.contains(said), "{at}: {text}");
    }
    Ok(())
}

/// Cut down from fd `cli.rs`, whose long help got a new sentence (#22540).
#[test]
fn a_line_of_help_text_gets_a_reason_and_no_stub() -> Result<(), String> {
    let source = "pub struct Arg(pub String);\nimpl Arg {\n    pub fn long_help(self, text: &str) -> Self {\n        Arg(self.0 + text)\n    }\n    pub fn named(self, text: &str) -> Self {\n        Arg(self.0 + text)\n    }\n}\npub fn exec(arg: Arg) -> Arg {\n    arg.long_help(\n        \"Execute a command.\\n\\\n         '{}': path\",\n    )\n}\npub fn exec_name(arg: Arg) -> Arg {\n    arg.named(\n        \"exec\",\n    )\n}\npub mod clap {}\n#[cfg(test)]\nmod tests {\n}\n";
    let scratch = Scratch::create("help_text", source)?;
    let help = stub(&scratch.0, "src/lib.rs:13", Some("return_value"), false)?;
    let said = String::from_utf8_lossy(&help.stderr).to_string();
    assert!(!help.status.success(), "{said}");
    assert!(said.contains("holds only help text"), "{said}");
    // The same text handed to another method is a value like any other.
    let name = stub(&scratch.0, "src/lib.rs:18", Some("return_value"), false)?;
    let said = String::from_utf8_lossy(&name.stdout).to_string();
    assert!(name.status.success(), "{said}");
    assert!(said.contains("exec_name("), "{said}");
    Ok(())
}

/// A builder that is not clap's has a `help` too: its text is part of the
/// value the function returns, so the stub stays (#22540).
#[test]
fn a_help_text_outside_a_command_line_keeps_its_stub() -> Result<(), String> {
    let source = "#[derive(Debug, PartialEq)]\npub struct Metric(pub String);\nimpl Metric {\n    pub fn help(self, text: &str) -> Self {\n        Metric(self.0 + text)\n    }\n}\npub fn requests() -> Metric {\n    Metric(String::new())\n        .help(\"Requests served\")\n}\n#[cfg(test)]\nmod tests {\n}\n";
    let scratch = Scratch::create("metric_help", source)?;
    let output = stub(&scratch.0, "src/lib.rs:10", Some("return_value"), false)?;
    let said = String::from_utf8_lossy(&output.stdout).to_string();
    assert!(output.status.success(), "{said}");
    assert!(said.contains("requests()"), "{said}");
    Ok(())
}
