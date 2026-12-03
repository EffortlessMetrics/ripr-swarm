//! #15954, #14230: a user's hunk, rename-limit, big-file, abbreviation and
//! diff-driver settings cannot change the patch `ripr check` analyzes, so one
//! range gives one `input_identity` and one set of changed lines on every
//! machine.
use super::common::fixture_git::{fixture_git_ok, fixture_git_output};
use super::{DeclaredHunkScratch, run_command, unique_external_workspace};
use std::fs;
use std::path::{Path, PathBuf};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn reorder(order: &[usize]) -> String {
    let bodies = [2, 0, 1, 1, 1];
    order
        .iter()
        .map(|&n| format!("pub fn f{n}() -> u8 {{\n    {}\n}}\n", bodies[n]))
        .collect::<Vec<_>>()
        .join("\n")
}

fn slide(names: &[(&str, u8)]) -> String {
    names
        .iter()
        .map(|(name, n)| format!("#[test]\nfn {name}() {{\n    check({n});\n}}\n"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn numbered(prefix: &str) -> String {
    (1..=12)
        .map(|n| format!("pub fn {prefix}_{n}() -> u16 {{ {n}00 }}\n"))
        .collect()
}

/// The identity and changed-line count `ripr check` reports for the range.
fn analyzed(root: &Path, base: &str) -> TestResult<(String, u64)> {
    let output = run_command(
        env!("CARGO_BIN_EXE_ripr"),
        Some(root),
        &[
            "check",
            "--base",
            base,
            "--committed",
            "--format",
            "json",
            "--quiet",
        ],
    )?;
    let json: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    let outcome = &json["analysis_outcome"]["outcome"];
    let identity = outcome["identity"]["input_identity"]
        .as_str()
        .ok_or_else(|| format!("no input_identity: {json}"))?
        .to_string();
    let lines = outcome["counts"]["changed_line_count"]
        .as_u64()
        .ok_or_else(|| format!("no changed_line_count: {json}"))?;
    Ok((identity, lines))
}

/// One commit with a stimulus for each ambient setting: a function reorder
/// that myers and histogram split differently, a test insertion the indent
/// heuristic slides, two inexact renames, and source files over 100 bytes.
/// Returns the workspace guard, its root and the base commit.
fn ambient_fixture(label: &str) -> TestResult<(DeclaredHunkScratch, PathBuf, String)> {
    let root = unique_external_workspace(label)?;
    let cleanup = DeclaredHunkScratch(root.clone());
    fs::create_dir_all(root.join("src"))?;
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"ambient\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    fixture_git_ok(&root, &["init", "-q"])?;
    for (key, value) in [
        ("core.autocrlf", "false"),
        ("commit.gpgsign", "false"),
        ("user.name", "Ambient"),
        ("user.email", "ambient@example.invalid"),
    ] {
        fixture_git_ok(&root, &["config", key, value])?;
    }
    let write = |path: &str, text: &str| fs::write(root.join(path), text);
    write(
        "src/lib.rs",
        "pub mod reorder;\npub mod slide;\npub mod one;\npub mod two;\n",
    )?;
    write("src/reorder.rs", &reorder(&[0, 1, 2, 3, 4]))?;
    write("src/slide.rs", &slide(&[("a", 1), ("c", 3)]))?;
    write("src/one.rs", &numbered("one"))?;
    write("src/two.rs", &numbered("two"))?;
    fixture_git_ok(&root, &["add", "."])?;
    fixture_git_ok(&root, &["commit", "-qm", "base"])?;
    let base = fixture_git_output(&root, &["rev-parse", "HEAD"])?
        .trim()
        .to_string();
    write(
        "src/lib.rs",
        "pub mod reorder;\npub mod slide;\npub mod uno;\npub mod dos;\n",
    )?;
    write("src/reorder.rs", &reorder(&[1, 3, 4, 0, 2]))?;
    write("src/slide.rs", &slide(&[("a", 1), ("b", 2), ("c", 3)]))?;
    for (old, new) in [("one", "uno"), ("two", "dos")] {
        fixture_git_ok(
            &root,
            &["mv", &format!("src/{old}.rs"), &format!("src/{new}.rs")],
        )?;
        write(
            &format!("src/{new}.rs"),
            &numbered(old).replace("{ 700 }", "{ 701 }"),
        )?;
    }
    fixture_git_ok(&root, &["add", "."])?;
    fixture_git_ok(&root, &["commit", "-qm", "change"])?;

    Ok((cleanup, root, base))
}

/// The five settings, each paired with the value that changed the patch.
const HOSTILE: [(&str, &str); 5] = [
    ("diff.algorithm", "histogram"),
    ("diff.indentHeuristic", "false"),
    ("diff.renameLimit", "1"),
    ("core.bigFileThreshold", "100"),
    ("core.abbrev", "12"),
];

#[test]
fn ambient_git_diff_settings_do_not_change_the_analyzed_input() -> TestResult {
    let (_cleanup, root, base) = ambient_fixture("diff-ambient-settings")?;
    let range = format!("{base}...HEAD");
    let raw_default = fixture_git_output(&root, &["diff", &range])?;
    let expected = analyzed(&root, &base)?;
    assert!(expected.1 > 0, "the fixture analyzed no changed lines");
    for (setting, value) in HOSTILE {
        fixture_git_ok(&root, &["config", setting, value])?;
        // Pin the stimulus: plain git under this setting gives another patch.
        let raw = fixture_git_output(&root, &["diff", &range])?;
        assert_ne!(raw, raw_default, "{setting}={value} does not discriminate");
        assert_eq!(
            analyzed(&root, &base)?,
            expected,
            "{setting}={value} changed the analyzed input"
        );
        fixture_git_ok(&root, &["config", "--unset", setting])?;
    }
    Ok(())
}

/// Whether this git is 2.40 or later, from `git version 2.43.0` (vendor
/// suffixes such as `.windows.1` or ` (Apple Git-154)` follow the numbers).
fn git_reads_driver_algorithm(version: &str) -> TestResult<bool> {
    let mut numbers = version
        .trim()
        .strip_prefix("git version ")
        .ok_or_else(|| format!("unrecognized git version line {version:?}"))?
        .split(|ch: char| !ch.is_ascii_digit())
        .map(str::parse::<u32>);
    let (Some(Ok(major)), Some(Ok(minor))) = (numbers.next(), numbers.next()) else {
        return Err(format!("unrecognized git version line {version:?}").into());
    };
    Ok((major, minor) >= (2, 40))
}

/// A per-path diff driver names its own algorithm, and git lets that win over
/// the `diff.algorithm` config pin; only the `--diff-algorithm` flag outranks
/// it. A `*.rs diff=<driver>` attribute line is ordinary, so a user whose
/// config sets that driver's algorithm would otherwise analyze a different
/// patch. The driver here is not a built-in one: git's built-in `rust` driver
/// also rewrites hunk-header function names, which is a separate input.
#[test]
fn a_diff_driver_algorithm_does_not_change_the_analyzed_input() -> TestResult {
    let (_cleanup, root, base) = ambient_fixture("diff-driver-algorithm")?;
    let range = format!("{base}...HEAD");
    let raw_default = fixture_git_output(&root, &["diff", &range])?;
    let expected = analyzed(&root, &base)?;
    assert!(expected.1 > 0, "the fixture analyzed no changed lines");
    fs::write(root.join(".git/info/attributes"), "*.rs diff=plain\n")?;
    fixture_git_ok(&root, &["config", "diff.plain.algorithm", "histogram"])?;
    // Git reads `diff.<driver>.algorithm` since 2.40. An older git ignores
    // it, so there the two plain patches match and only the last assertion
    // applies. From 2.40 on, pin the stimulus twice: the driver changes plain
    // git's patch, and it still does under the `diff.algorithm` config pin.
    let raw = fixture_git_output(&root, &["diff", &range])?;
    let version = fixture_git_output(&root, &["--version"])?;
    if git_reads_driver_algorithm(&version)? {
        assert_ne!(
            raw, raw_default,
            "the driver algorithm does not discriminate"
        );
        let config_pinned =
            fixture_git_output(&root, &["-c", "diff.algorithm=myers", "diff", &range])?;
        assert_eq!(
            config_pinned, raw,
            "the config pin now outranks a driver algorithm; this case no longer needs the flag"
        );
    } else {
        assert_eq!(
            raw, raw_default,
            "{version:?} predates driver algorithms yet changed the patch"
        );
    }
    assert_eq!(
        analyzed(&root, &base)?,
        expected,
        "a diff driver algorithm changed the analyzed input"
    );
    Ok(())
}

/// The `pr.diff` bytes the "Capture pull request diff" packet step records
/// for a pull request against `refs/remotes/origin/main`.
fn captured_pr_diff(root: &Path) -> TestResult<Vec<u8>> {
    let output = super::run_command_with_env(
        env!("CARGO_BIN_EXE_ripr"),
        root,
        &[
            "reports",
            "ci-packet",
            "--root",
            ".",
            "--step",
            "Capture pull request diff",
        ],
        &[
            ("GITHUB_EVENT_NAME", "pull_request"),
            ("GITHUB_BASE_REF", "main"),
            ("GITHUB_EVENT_PATH", ""),
        ],
    )?;
    assert!(
        output.status.success(),
        "ci-packet capture failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(fs::read(root.join("target/ripr/reports/pr.diff"))?)
}

/// The two ways a path's diff driver moves the text after a hunk header's
/// closing `@@`: git's built-in `rust` patterns, and a personal
/// `diff.<driver>.xfuncname`. Each is an attribute line plus optional config.
const FUNCTION_NAME_DRIVERS: [(&str, Option<&str>); 2] = [
    ("rust", None),
    ("named", Some("^(pub mod .*|#\\[test\\])$")),
];

/// The hunk headers of a patch that carry text after the closing `@@`.
fn section_headings(patch: &str) -> Vec<&str> {
    patch
        .lines()
        .filter(|line| line.starts_with("@@ -"))
        .filter_map(|line| line.split_once(" @@ ").map(|(_, heading)| heading))
        .collect()
}

/// Point every `.rs` path at `driver` through the repository's private
/// attributes file, which is where a personal setting lives.
fn use_diff_driver(root: &Path, driver: &str, xfuncname: Option<&str>) -> TestResult {
    fs::write(
        root.join(".git/info/attributes"),
        format!("*.rs diff={driver}\n"),
    )?;
    if let Some(pattern) = xfuncname {
        fixture_git_ok(
            root,
            &["config", &format!("diff.{driver}.xfuncname"), pattern],
        )?;
    }
    Ok(())
}

/// A diff driver chooses the line git prints after a hunk header's closing
/// `@@` (#14230). Git has no flag for it, so the loader drops the text: the
/// same range gives the same identity whichever driver the user's attributes
/// name.
#[test]
fn a_diff_driver_function_name_does_not_change_the_analyzed_input() -> TestResult {
    let (_cleanup, root, base) = ambient_fixture("diff-driver-function-name")?;
    let range = format!("{base}...HEAD");
    let zero_context = |root: &Path| fixture_git_output(root, &["diff", "--unified=0", &range]);
    let raw_default = zero_context(&root)?;
    assert!(
        !section_headings(&raw_default).is_empty(),
        "plain git printed no heading to vary: {raw_default}"
    );
    let expected = analyzed(&root, &base)?;
    assert!(expected.1 > 0, "the fixture analyzed no changed lines");
    for (driver, xfuncname) in FUNCTION_NAME_DRIVERS {
        use_diff_driver(&root, driver, xfuncname)?;
        // Pin the stimulus: the driver moves a heading and nothing else.
        let raw = zero_context(&root)?;
        assert_ne!(
            section_headings(&raw),
            section_headings(&raw_default),
            "diff={driver} does not discriminate"
        );
        assert_eq!(
            analyzed(&root, &base)?,
            expected,
            "diff={driver} changed the analyzed input"
        );
    }
    Ok(())
}

/// The recorded `pr.diff` goes through the same loader, so it carries no
/// heading and a diff driver cannot change its bytes (#14230).
#[test]
fn ci_packet_diff_capture_ignores_a_diff_driver_function_name() -> TestResult {
    let (_cleanup, root, base) = ambient_fixture("ci-packet-driver-function-name")?;
    fixture_git_ok(&root, &["update-ref", "refs/remotes/origin/main", &base])?;
    let range = format!("{base}...HEAD");
    // Plain git in the packet's presentation: whole blob ids, binary hunks.
    let plain =
        |root: &Path| fixture_git_output(root, &["diff", "--full-index", "--binary", &range]);
    let raw_default = plain(&root)?;
    assert!(
        !section_headings(&raw_default).is_empty(),
        "plain git printed no heading to vary: {raw_default}"
    );
    let expected = captured_pr_diff(&root)?;
    // The capture is plain git's patch with each heading cut and nothing
    // else touched: every other line, body lines included, is git's own.
    let without_headings: String = raw_default
        .lines()
        .map(|line| match line.split_once(" @@ ") {
            Some((header, _)) if line.starts_with("@@ -") => format!("{header} @@\n"),
            _ => format!("{line}\n"),
        })
        .collect();
    assert_ne!(without_headings, raw_default, "no heading was cut");
    assert_eq!(
        String::from_utf8_lossy(&expected),
        without_headings,
        "the capture is not plain git's patch minus its headings"
    );
    // With the packet's three context lines the built-in `rust` patterns
    // pick the lines plain git picks in this fixture, so only the named
    // driver is a stimulus here; the analysis test above covers both.
    for (driver, xfuncname) in FUNCTION_NAME_DRIVERS
        .into_iter()
        .filter(|(_, xfuncname)| xfuncname.is_some())
    {
        use_diff_driver(&root, driver, xfuncname)?;
        let raw = plain(&root)?;
        assert_ne!(
            section_headings(&raw),
            section_headings(&raw_default),
            "diff={driver} does not discriminate"
        );
        assert!(
            captured_pr_diff(&root)? == expected,
            "diff={driver} changed the captured pr.diff"
        );
    }
    Ok(())
}

/// The packet a pull-request workflow records (`reports ci-packet`, step
/// "Capture pull request diff") is captured through the same pinned argv as
/// analysis (#9365), so no ambient setting changes the recorded bytes.
#[test]
fn ci_packet_diff_capture_ignores_ambient_git_diff_settings() -> TestResult {
    let (_cleanup, root, base) = ambient_fixture("ci-packet-ambient-settings")?;
    fixture_git_ok(&root, &["update-ref", "refs/remotes/origin/main", &base])?;
    let capture = || captured_pr_diff(&root);
    let range = format!("{base}...HEAD");
    let raw_default = fixture_git_output(&root, &["diff", &range])?;
    let expected = capture()?;
    let text = String::from_utf8_lossy(&expected).into_owned();
    // Pin the default capture: both renames, text sections, full blob ids.
    assert_eq!(text.matches("rename from ").count(), 2, "{text}");
    assert!(!text.contains("Binary files"), "{text}");
    let full = fixture_git_output(&root, &["rev-parse", "HEAD"])?
        .trim()
        .len();
    for line in text.lines().filter(|line| line.starts_with("index ")) {
        let ids = line["index ".len()..]
            .split_whitespace()
            .next()
            .and_then(|ids| ids.split_once(".."));
        assert!(
            ids.is_some_and(|(old, new)| old.len() == full && new.len() == full),
            "abbreviated index line {line:?}"
        );
    }
    for (setting, value) in HOSTILE {
        fixture_git_ok(&root, &["config", setting, value])?;
        let raw = fixture_git_output(&root, &["diff", &range])?;
        assert_ne!(raw, raw_default, "{setting}={value} does not discriminate");
        assert!(
            capture()? == expected,
            "{setting}={value} changed the captured pr.diff"
        );
        fixture_git_ok(&root, &["config", "--unset", setting])?;
    }
    Ok(())
}
