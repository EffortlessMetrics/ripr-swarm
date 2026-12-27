//! #21972: a changed tail read `exposed` under a test that passes on both
//! versions when the diff also removed a comment, a blank line, a print or an
//! unused `let` above it. The change was read as a one-line change whose old
//! line kept a number that was too high, so the old function could not be
//! rebuilt and the two returned values were never compared.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Lines the diff removes above the old tail, none of which can decide it.
const REMOVED_ABOVE: [&str; 5] = [
    "    // c\n",
    "\n",
    "    println!(\"cut\");\n",
    "    let _unused = 3;\n",
    "    // c\n\n    // d\n",
];

/// Diff lines below the old tail: removed ones, and kept ones that stay below
/// the new tail too.
const BELOW: [&str; 4] = [
    "",
    "-    // gone\n",
    "     // keep\n",
    "     // keep\n-    // gone\n",
];

/// The class of the changed tail `n` of `cut`, whose old body is `above` and
/// `old_tail`, with the diff lines `below` after it. With `neighbours`, the function before `cut` and the one
/// after it each lose a comment in the same diff.
fn class_of(
    above: &str,
    old_tail: &str,
    below: &str,
    assertion: &str,
    neighbours: bool,
) -> Result<ExposureClass, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "ripr-removed-above-tail-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(path.join("src")).map_err(|error| error.to_string())?;
    let scratch = Scratch(path);
    let root = &scratch.0;
    let removed: String = format!("{above}    {old_tail}\n")
        .lines()
        .map(|line| format!("-{line}\n"))
        .collect();
    let kept: String = below
        .lines()
        .filter_map(|line| line.strip_prefix(' '))
        .map(|line| format!("{line}\n"))
        .collect();
    let stays = kept.lines().count();
    let count = removed.lines().count() + below.lines().count();
    let extra = if neighbours { "-    // gone\n" } else { "" };
    let around = 3 + usize::from(neighbours);
    let shift = usize::from(neighbours);
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n\
         @@ -1,{around} +1,3 @@\n pub fn first() -> u8 {{\n{extra}     1\n }}\n\
         @@ -{},{} +4,{} @@\n pub fn cut(n: i32, m: i32) -> i32 {{\n{removed}+    n\n{below} }}\n\
         @@ -{},{around} +{},3 @@\n pub fn last() -> u8 {{\n{extra}     2\n }}\n",
        4 + shift,
        2 + count,
        3 + stays,
        6 + shift + count,
        7 + stays,
    );
    let source = format!(
        "pub fn first() -> u8 {{\n    1\n}}\n\
         pub fn cut(n: i32, m: i32) -> i32 {{\n    n\n{kept}}}\n\
         pub fn last() -> u8 {{\n    2\n}}\n\
         #[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn t() {{\n        {assertion}\n    }}\n}}\n"
    );
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
    std::fs::write(root.join("Cargo.toml"), manifest).map_err(|error| error.to_string())?;
    std::fs::write(root.join("src/lib.rs"), source).map_err(|error| error.to_string())?;
    std::fs::write(root.join("change.diff"), diff).map_err(|error| error.to_string())?;
    let report = check_workspace(CheckInput {
        root: root.clone(),
        diff_file: Some(root.join("change.diff")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let mut tails = report.findings.iter().filter(|finding| {
        finding.probe.family == ProbeFamily::ReturnValue && finding.probe.location.line == 5
    });
    match (tails.next(), tails.next()) {
        (Some(finding), None) => Ok(finding.class.clone()),
        other => Err(format!("premise: one finding on the tail, got {other:?}")),
    }
}

/// Every reading of the changed tail for `rows` of (old tail, assertion).
fn readings(rows: &[(&str, &str)]) -> Result<Vec<(String, ExposureClass)>, String> {
    let mut out = Vec::new();
    for (old_tail, assertion) in rows {
        for above in REMOVED_ABOVE {
            for below in BELOW {
                for neighbours in [false, true] {
                    out.push((
                        format!(
                            "{above:?} above `{old_tail}`, {below:?} below, {assertion}, neighbours {neighbours}"
                        ),
                        class_of(above, old_tail, below, assertion, neighbours)?,
                    ));
                }
            }
        }
    }
    Ok(out)
}

#[test]
fn a_test_that_passes_on_both_versions_is_not_exposed() -> Result<(), String> {
    let wrong: Vec<_> = readings(&[
        ("n - m", "assert_eq!(cut(4, 0), 4);"),
        ("n + m", "assert_eq!(cut(4, 0), 4);"),
        ("n | m", "assert_eq!(cut(4, 0), 4);"),
        ("n * m", "assert_eq!(cut(4, 1), 4);"),
        ("n * n", "assert_eq!(cut(1, 4), 1);"),
    ])?
    .into_iter()
    .filter(|(_, class)| *class == ExposureClass::Exposed)
    .collect();
    assert!(wrong.is_empty(), "read exposed: {wrong:#?}");
    Ok(())
}

#[test]
fn a_test_that_tells_the_versions_apart_stays_exposed() -> Result<(), String> {
    let wrong: Vec<_> = readings(&[
        ("n - m", "assert_eq!(cut(4, 1), 4);"),
        ("n + m", "assert_eq!(cut(4, 1), 4);"),
        ("n | m", "assert_eq!(cut(4, 1), 4);"),
        ("n * m", "assert_eq!(cut(4, 2), 4);"),
        ("n * n", "assert_eq!(cut(4, 1), 4);"),
    ])?
    .into_iter()
    .filter(|(_, class)| *class != ExposureClass::Exposed)
    .collect();
    assert!(wrong.is_empty(), "lost exposed: {wrong:#?}");
    Ok(())
}
