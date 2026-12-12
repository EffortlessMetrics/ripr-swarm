//! `ripr config validate` reports every structural `ripr.toml` error in one
//! run, in file order, each with its own excerpt and hint (#17935).

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct ScratchDir(PathBuf);

impl Drop for ScratchDir {
    fn drop(&mut self) {
        if let Ok(()) = std::fs::remove_dir_all(&self.0) {}
    }
}

/// Exit code and stderr of `config validate` on one `ripr.toml`.
fn validate(toml: &str) -> Result<(Option<i32>, String), String> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-config-all-errors-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _guard = ScratchDir(dir.clone());
    std::fs::create_dir_all(&dir).map_err(|error| format!("create scratch dir: {error}"))?;
    std::fs::write(dir.join("ripr.toml"), toml)
        .map_err(|error| format!("write ripr.toml: {error}"))?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(&dir)
        .args(["config", "validate", "--root", "."])
        .output()
        .map_err(|error| format!("spawn ripr: {error}"))?;
    Ok((
        output.status.code(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    ))
}

fn position(haystack: &str, needle: &str) -> Result<usize, String> {
    haystack
        .find(needle)
        .ok_or_else(|| format!("missing `{needle}` in:\n{haystack}"))
}

/// The issue's repro: a typo, an unknown table and a wrong-typed value in
/// three tables, all named by one run, in file order.
#[test]
fn three_mistakes_are_all_reported_in_file_order() -> Result<(), String> {
    let (code, stderr) = validate(
        "mdoe = \"fast\"\n\n[output]\nexposd = true\n\n[analysis]\nseam_diagnostics = \"yes\"\n",
    )?;
    if code != Some(2) {
        return Err(format!("expected exit 2, got {code:?}:\n{stderr}"));
    }
    let first = position(&stderr, "TOML parse error at line 1, column 1")?;
    let second = position(&stderr, "TOML parse error at line 3, column 2")?;
    let third = position(&stderr, "TOML parse error at line 7, column 1")?;
    if !(first < second && second < third) {
        return Err(format!("errors are not in file order:\n{stderr}"));
    }
    for needle in [
        "unknown field `mdoe`",
        "unknown field `output`",
        "unknown field `seam_diagnostics`",
        "`seam_diagnostics` is a valid key, but it belongs under [lsp]",
        "ripr.toml has 3 errors, listed above in file order",
    ] {
        position(&stderr, needle)?;
    }
    Ok(())
}

/// A typo inside a table and a type error in the same table are both named.
#[test]
fn a_type_error_and_an_unknown_key_in_one_table_are_both_reported() -> Result<(), String> {
    let (code, stderr) = validate(
        "[analysis]\ninclude_unchanged_tests = \"yes\"\nmdoe = \"fast\"\n\n[reports]\nmax_related_tests = \"many\"\n",
    )?;
    if code != Some(2) {
        return Err(format!("expected exit 2, got {code:?}:\n{stderr}"));
    }
    let type_error = position(&stderr, "TOML parse error at line 2")?;
    let unknown = position(&stderr, "TOML parse error at line 3")?;
    let other_table = position(&stderr, "TOML parse error at line 6")?;
    if !(type_error < unknown && unknown < other_table) {
        return Err(format!("errors are not in file order:\n{stderr}"));
    }
    for needle in [
        "invalid type: string \"yes\", expected true or false",
        "unknown field `mdoe`",
        "invalid type: string \"many\"",
        "ripr.toml has 3 errors",
    ] {
        position(&stderr, needle)?;
    }
    Ok(())
}

#[test]
fn a_bad_python_pattern_keeps_the_other_elements_and_their_spans() -> Result<(), String> {
    let (code, stderr) = validate(
        "[languages.python]\nexcluded_file_patterns = [\n \"generated.py\",\n 3,\n false,\n]\n[analysis]\nmdoe = \"draft\"\n",
    )?;
    let integer = position(&stderr, "TOML parse error at line 4, column 2")?;
    let boolean = position(&stderr, "TOML parse error at line 5, column 2")?;
    let typo = position(&stderr, "unknown field `mdoe`")?;
    if code != Some(2) || !(integer < boolean && boolean < typo) {
        return Err(format!(
            "expected exit 2 and errors in file order:\n{stderr}"
        ));
    }
    position(
        &stderr,
        "ripr.toml has 3 errors, listed above in file order",
    )?;
    Ok(())
}

#[test]
fn a_mistyped_override_keeps_later_table_errors() -> Result<(), String> {
    let (code, stderr) = validate("overrides = [3, {path = false}, {crate = 4}]\n")?;
    if code != Some(2) {
        return Err(format!("expected exit 2, got {code:?}:\n{stderr}"));
    }
    for needle in [
        "invalid type: integer `3`, expected a table",
        "invalid type: boolean `false`, expected a quoted string",
        "invalid type: integer `4`, expected a quoted string",
        "ripr.toml has 3 errors",
    ] {
        position(&stderr, needle)?;
    }
    Ok(())
}

/// One mistake keeps today's text exactly: no count line, no extra block.
#[test]
fn a_single_error_keeps_its_text() -> Result<(), String> {
    let (code, stderr) = validate("[analysis]\nseam_diagnostics = true\n")?;
    let expected = "invalid ripr.toml: TOML parse error at line 2, column 1\n  |\n2 | seam_diagnostics = true\n  | ^^^^^^^^^^^^^^^^\nunknown field `seam_diagnostics`, expected one of `mode`, `include_unchanged_tests`, `production_like_targets`, `test_harnesses`\n\n`seam_diagnostics` is a valid key, but it belongs under [lsp]\nFix the error above in ripr.toml and rerun;";
    if code != Some(2) || !stderr.contains(expected) {
        return Err(format!(
            "single-error text changed (exit {code:?}):\n{stderr}"
        ));
    }
    if stderr.contains("errors, listed above") || stderr.matches("TOML parse error").count() != 1 {
        return Err(format!("single error grew extra output:\n{stderr}"));
    }
    Ok(())
}
