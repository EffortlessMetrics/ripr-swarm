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

/// `ripr check --format json` for the committed range.
fn check_json(root: &Path, base: &str) -> TestResult<serde_json::Value> {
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
    Ok(serde_json::from_slice(&output.stdout)?)
}

/// The identity and changed-line count `ripr check` reports for the range.
fn analyzed(root: &Path, base: &str) -> TestResult<(String, u64)> {
    let json = check_json(root, base)?;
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

/// The ways a setting outside the repository makes git print a source file
/// as binary: an attribute line for the private attributes file, plus an
/// optional config key and value.
const BINARY_RENDERINGS: [(&str, Option<(&str, &str)>); 3] = [
    ("*.rs -diff\n", None),
    ("*.rs binary\n", None),
    ("*.rs diff=opaque\n", Some(("diff.opaque.binary", "true"))),
];

/// Replace the repository's private attributes with `attributes` and set
/// the optional config key.
fn use_private_attributes(
    root: &Path,
    attributes: &str,
    config: Option<(&str, &str)>,
) -> TestResult {
    fs::write(root.join(".git/info/attributes"), attributes)?;
    if let Some((key, value)) = config {
        fixture_git_ok(root, &["config", key, value])?;
    }
    Ok(())
}

/// A `-diff` or `binary` attribute, or a driver marked binary, makes git
/// print `Binary files differ` for a source file (#14230). The private
/// attributes file and `core.attributesFile` are not part of the repository,
/// so the loader reads such a file again as text: the same range gives the
/// same identity and the same changed lines. The fixture's two renames are
/// among the files read again.
#[test]
fn a_personal_binary_attribute_does_not_change_the_analyzed_input() -> TestResult {
    let (_cleanup, root, base) = ambient_fixture("personal-binary-attribute")?;
    let range = format!("{base}...HEAD");
    let zero_context = |root: &Path| fixture_git_output(root, &["diff", "--unified=0", &range]);
    assert!(
        !zero_context(&root)?.contains("Binary files "),
        "plain git already prints a binary file"
    );
    let expected = analyzed(&root, &base)?;
    assert!(expected.1 > 0, "the fixture analyzed no changed lines");
    for (attributes, config) in BINARY_RENDERINGS {
        use_private_attributes(&root, attributes, config)?;
        // Pin the stimulus: git prints no hunk for any source file.
        let raw = zero_context(&root)?;
        assert!(
            raw.contains("Binary files ") && !raw.contains("@@ -"),
            "{attributes:?} does not discriminate: {raw}"
        );
        assert_eq!(
            analyzed(&root, &base)?,
            expected,
            "{attributes:?} changed the analyzed input"
        );
    }
    // The same attribute from the user's own attributes file.
    use_private_attributes(&root, "", None)?;
    fs::write(root.join(".git/personal-attributes"), "*.rs -diff\n")?;
    // Git spells the path itself: the fixture root is canonical, which on
    // Windows is a `\\?\` path git cannot open as a config value.
    let git_dir = fixture_git_output(&root, &["rev-parse", "--absolute-git-dir"])?;
    let personal = format!("{}/personal-attributes", git_dir.trim());
    fixture_git_ok(&root, &["config", "core.attributesFile", &personal])?;
    assert!(
        zero_context(&root)?.contains("Binary files "),
        "core.attributesFile does not discriminate"
    );
    assert_eq!(
        analyzed(&root, &base)?,
        expected,
        "core.attributesFile changed the analyzed input"
    );
    Ok(())
}

/// The source files of `json`'s binary-rendering limitation, as one detail
/// string, or `None` when the run carries no such limitation.
fn binary_source_limitation(json: &serde_json::Value) -> Option<String> {
    json["analysis_outcome"]["outcome"]["limitations"]
        .as_array()?
        .iter()
        .filter_map(|limitation| limitation["bounded_detail"].as_str())
        .find(|detail| detail.contains("rendered by git as binary"))
        .map(str::to_string)
}

/// The text read is taken only for text (#14230). A UTF-16 source file and
/// an image stay as git printed them with or without the attribute, so the
/// UTF-16 file is still named as unread (#15324) and the answer is the same
/// on both checkouts. A Latin-1 source file is text to git, so it is text
/// under the attribute too, and a deleted source file keeps its removed
/// lines in the patch. A directory whose name ends in ` b` and a symlink
/// replaced by a regular file are read by their whole path and their own
/// section. The package sits below the repository top, so the
/// second read names its paths from the package root.
#[test]
fn a_binary_attribute_leaves_a_file_that_is_not_text_disclosed() -> TestResult {
    let top = unique_external_workspace("binary-attribute-not-text")?;
    let _cleanup = DeclaredHunkScratch(top.clone());
    let root = top.join("member");
    fs::create_dir_all(root.join("src"))?;
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"member\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    fixture_git_ok(&top, &["init", "-q"])?;
    for (key, value) in [
        ("core.autocrlf", "false"),
        // Where `git init` finds no symlink support (Windows) it sets this
        // to false, and `git add` then keeps `src/link.rs` a symlink: no
        // type change, and git prints a symlink as text under any attribute.
        ("core.symlinks", "true"),
        ("commit.gpgsign", "false"),
        ("user.name", "Ambient"),
        ("user.email", "ambient@example.invalid"),
    ] {
        fixture_git_ok(&top, &["config", key, value])?;
    }
    let utf16 = |text: &str| -> Vec<u8> {
        std::iter::once(0xfeff)
            .chain(text.encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect()
    };
    fs::write(
        root.join("src/lib.rs"),
        "pub fn fee(amount: u32) -> u32 {\n    amount + 1\n}\n",
    )?;
    fs::write(
        root.join("src/wide.rs"),
        utf16("pub fn wide() -> u32 {\n    1\n}\n"),
    )?;
    fs::write(
        root.join("src/latin.rs"),
        b"// caf\xe9\npub fn latin() {}\n",
    )?;
    fs::write(
        root.join("src/gone.rs"),
        "pub fn gone() -> u32 {\n    1\n}\n",
    )?;
    fs::write(root.join("logo.png"), [0x89, b'P', b'N', b'G', 0, 1, 2, 3])?;
    fs::create_dir_all(root.join("src/feature b"))?;
    fs::write(
        root.join("src/feature b/logic.rs"),
        "pub fn logic() -> u32 {\n    1\n}\n",
    )?;
    fixture_git_ok(&top, &["add", "."])?;
    // `src/link.rs` starts as a symlink, staged by mode so that no platform
    // has to create one.
    fs::write(top.join("link-target"), "lib.rs")?;
    let target = fixture_git_output(&top, &["hash-object", "-w", "link-target"])?;
    fs::remove_file(top.join("link-target"))?;
    fixture_git_ok(
        &top,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("120000,{},member/src/link.rs", target.trim()),
        ],
    )?;
    fixture_git_ok(&top, &["commit", "-qm", "base"])?;
    let base = fixture_git_output(&top, &["rev-parse", "HEAD"])?
        .trim()
        .to_string();
    fs::write(
        root.join("src/lib.rs"),
        "pub fn fee(amount: u32) -> u32 {\n    amount + 2\n}\n",
    )?;
    fs::write(
        root.join("src/wide.rs"),
        utf16("pub fn wide() -> u32 {\n    2\n}\n"),
    )?;
    fs::write(root.join("src/latin.rs"), b"// th\xe9\npub fn latin() {}\n")?;
    fs::remove_file(root.join("src/gone.rs"))?;
    fs::write(root.join("logo.png"), [0x89, b'P', b'N', b'G', 0, 3, 2, 1])?;
    fs::write(
        root.join("src/feature b/logic.rs"),
        "pub fn logic() -> u32 {\n    2\n}\n",
    )?;
    fs::write(
        root.join("src/link.rs"),
        "pub fn link() -> u32 {\n    3\n}\n",
    )?;
    fixture_git_ok(&top, &["add", "."])?;
    fixture_git_ok(&top, &["commit", "-qm", "change"])?;

    let range = format!("{base}...HEAD");
    // `--numstat` writes `-\t-\t<path>` for a file git takes for binary.
    let binary_sections = |top: &Path| -> TestResult<usize> {
        Ok(fixture_git_output(top, &["diff", "--numstat", &range])?
            .lines()
            .filter(|line| line.starts_with("-\t-\t"))
            .count())
    };
    assert_eq!(binary_sections(&top)?, 2, "the image and the UTF-16 file");
    let plain = check_json(&root, &base)?;
    let expected = analyzed(&root, &base)?;
    assert!(expected.1 > 0, "the UTF-8 source file was not analyzed");
    let unread = binary_source_limitation(&plain).ok_or("the UTF-16 file is not disclosed")?;
    assert!(
        unread.ends_with("src/wide.rs") && !unread.contains("lib.rs"),
        "{unread}"
    );

    fs::write(top.join(".git/info/attributes"), "* binary\n")?;
    assert_eq!(binary_sections(&top)?, 7, "the attribute hides the rest");
    assert_eq!(
        analyzed(&root, &base)?,
        expected,
        "the attribute changed the analyzed input"
    );
    assert_eq!(
        binary_source_limitation(&check_json(&root, &base)?),
        Some(unread),
        "the attribute changed which file is named as unread"
    );
    Ok(())
}

/// The recorded `pr.diff` takes the same text read, so a personal `binary`
/// attribute does not turn its source hunks into binary payloads (#14230).
#[test]
fn ci_packet_diff_capture_ignores_a_personal_binary_attribute() -> TestResult {
    let (_cleanup, root, base) = ambient_fixture("ci-packet-binary-attribute")?;
    fixture_git_ok(&root, &["update-ref", "refs/remotes/origin/main", &base])?;
    let range = format!("{base}...HEAD");
    let plain = |root: &Path| fixture_git_output(root, &["diff", "--binary", &range]);
    assert!(!plain(&root)?.contains("GIT binary patch"));
    let expected = captured_pr_diff(&root)?;
    assert!(
        String::from_utf8_lossy(&expected).contains("@@ -"),
        "the capture holds no hunk"
    );
    for (attributes, config) in BINARY_RENDERINGS {
        use_private_attributes(&root, attributes, config)?;
        let raw = plain(&root)?;
        assert!(
            raw.contains("GIT binary patch") && !raw.contains("@@ -"),
            "{attributes:?} does not discriminate: {raw}"
        );
        assert!(
            captured_pr_diff(&root)? == expected,
            "{attributes:?} changed the captured pr.diff"
        );
    }
    Ok(())
}

/// The packet describes the repository range, even from a member directory.
/// Both commands check member paths relative to the analyzed root (#21742, #21811).
#[test]
fn ambient_relative_keeps_the_packet_whole_and_diff_scoped() -> TestResult {
    let root = super::no_origin_master_repo("packet-relative", "main")?;
    let _cleanup = DeclaredHunkScratch(root.clone());
    // The first commit after main changes only src/lib.rs outside the member.
    let member = root.join("member[1]");
    fs::create_dir_all(member.join("src"))?;
    fs::copy(root.join("Cargo.toml"), member.join("Cargo.toml"))?;
    fs::write(
        member.join("src/lib.rs"),
        "pub fn inside(n: i32) -> bool { n > 9 }\n",
    )?;
    fixture_git_ok(&member, &["add", "src/lib.rs"])?;
    fixture_git_ok(&root, &["commit", "-qm", "inside"])?;

    for (head, count) in [("HEAD", 2), ("HEAD~1", 1)] {
        let packet = |dir: &Path, selected: &str| -> TestResult<(String, String)> {
            let mut args = vec!["pr-evidence", "--base", "main", "--head", head];
            if selected != "." {
                args.extend(["--root", selected]);
            }
            let output = super::run_pr_evidence_in_fixture(dir, &args)?;
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(output.status.success(), "{stderr}");
            assert!(!stderr.contains("range has no changes"), "{stderr}");
            let out = dir.join("target/ripr/pr");
            let json: serde_json::Value =
                serde_json::from_slice(&fs::read(out.join("repo-exposure.json"))?)?;
            if dir == root && selected == "." {
                assert_eq!(json["status"], "advisory", "{json}");
            } else {
                assert_eq!(json["status"], "incomplete", "{json}");
                assert_eq!(json["warnings"][0]["path"], "src/lib.rs");
                let md = fs::read_to_string(out.join("repo-exposure.md"))?;
                assert!(
                    md.contains("not analyzed") && md.contains("src/lib.rs"),
                    "{md}"
                );
                let summary = &json["summary"];
                if head == "HEAD" {
                    assert_eq!(summary["no_static_path"], 2, "{json}");
                    assert_eq!(summary["requires_targeted_mutation"], true, "{json}");
                    let route = &summary["targeted_mutation_route"];
                    if selected == "." {
                        assert_eq!(route["status"], "candidate", "{route}");
                    } else {
                        assert_eq!(route["status"], "static_limitation", "{route}");
                        assert_eq!(route["candidates"], serde_json::json!([]));
                        assert_eq!(route["limitations"][0]["kind"], "different_workspace_root");
                    }
                } else {
                    assert_eq!(summary["severe_gaps"], 0);
                    assert_eq!(summary["requires_targeted_mutation"], false);
                    let route = &summary["targeted_mutation_route"];
                    assert_eq!(route["status"], "not_required");
                    assert_eq!(route["limitations"][0]["kind"], "incomplete_analysis");
                    assert_eq!(summary["routing_reason"], "analysis incomplete");
                }
            }
            assert_eq!(json["summary"]["changed_files"], count, "{json}");
            Ok((
                fs::read_to_string(out.join("pr.diff"))?,
                json["summary"]["changed_files_sha256"]
                    .as_str()
                    .ok_or("missing changed-file digest")?
                    .to_owned(),
            ))
        };

        fixture_git_ok(&root, &["config", "diff.relative", "false"])?;
        let expected = packet(&root, ".")?;
        assert!(expected.0.contains("+++ b/src/lib.rs"));
        assert_eq!(
            expected.0.contains("+++ b/member[1]/src/lib.rs"),
            head == "HEAD"
        );
        assert_eq!(packet(&member, ".")?, expected);
        assert_eq!(packet(&root, "member[1]")?, expected);
        fixture_git_ok(&root, &["config", "diff.relative", "true"])?;
        assert_eq!(packet(&member, ".")?, expected);
        assert_eq!(packet(&root, "member[1]")?, expected);
        // Force a second read of the literal bracketed path as text.
        use_private_attributes(&root, "*.rs -diff\n", None)?;
        assert_eq!(packet(&member, ".")?, expected);
        use_private_attributes(&root, "", None)?;

        let routed = super::run_command_with_env(
            env!("CARGO_BIN_EXE_ripr"),
            &member,
            &["impacted-evidence"],
            &[("GITHUB_PR_LABELS", ""), ("PR_LABELS", "")],
        )?;
        let route = member.join("target/xtask/impacted-evidence/latest.json");
        if head == "HEAD" {
            assert!(routed.status.success(), "{routed:?}");
            let value: serde_json::Value = serde_json::from_slice(&fs::read(&route)?)?;
            assert_eq!(value["status"], "incomplete");
            assert_eq!(value["summary"]["mutation_mode"], "targeted");
        } else {
            assert!(!routed.status.success(), "{routed:?}");
            assert!(String::from_utf8_lossy(&routed.stderr).contains("incomplete"));
            assert!(!route.exists(), "stale routing remained after the refusal");
        }

        let diff = super::run_pr_evidence_in_fixture(
            &member,
            &[
                "diff", "--root", ".", "--base", "main", "--head", head, "--format", "json",
            ],
        )?;
        assert!(
            diff.status.success(),
            "{}",
            String::from_utf8_lossy(&diff.stderr)
        );
        let json: serde_json::Value = serde_json::from_slice(&diff.stdout)?;
        assert_eq!(json["summary"]["changed_files"], count - 1, "{json}");
        if head == "HEAD" {
            assert_eq!(json["changed_files"][0]["path"], "src/lib.rs");
        }
    }

    // A member-only range needs no disclosure and retains its real findings.
    let output = super::run_pr_evidence_in_fixture(
        &member,
        &["pr-evidence", "--base", "HEAD~1", "--head", "HEAD"],
    )?;
    assert!(output.status.success(), "{output:?}");
    let packet: serde_json::Value =
        serde_json::from_slice(&fs::read(member.join("target/ripr/pr/repo-exposure.json"))?)?;
    assert_eq!(packet["status"], "advisory", "{packet}");
    assert_eq!(packet["summary"]["no_static_path"], 2, "{packet}");

    // A failed member patch read leaves an error packet with routing
    // booleans. Even an explicit label cannot turn that into a valid route.
    let mut error = packet;
    error["status"] = serde_json::json!("error");
    fs::write(
        member.join("target/ripr/pr/repo-exposure.json"),
        serde_json::to_vec(&error)?,
    )?;
    let routed =
        super::run_pr_evidence_in_fixture(&member, &["impacted-evidence", "--label", "mutation"])?;
    assert!(!routed.status.success(), "{routed:?}");
    let stderr = String::from_utf8_lossy(&routed.stderr);
    for cue in [
        "producer failed",
        "ripr pr-evidence",
        "--root",
        "--base",
        "--head",
        "ripr impacted-evidence --pr-evidence",
    ] {
        assert!(stderr.contains(cue), "missing {cue} in {stderr}");
    }
    Ok(())
}

#[test]
fn pr_evidence_keeps_incomplete_analysis_even_at_the_repository_root() -> TestResult {
    let root = super::no_origin_master_repo("packet-incomplete", "main")?;
    let _cleanup = DeclaredHunkScratch(root.clone());
    fs::write(root.join("src/binary.rs"), b"fn zero() {}\0\n")?;
    fixture_git_ok(&root, &["add", "src/binary.rs"])?;
    fixture_git_ok(&root, &["commit", "-qm", "binary source"])?;
    let output = super::run_pr_evidence_in_fixture(
        &root,
        &["pr-evidence", "--base", "HEAD~1", "--head", "HEAD"],
    )?;
    assert!(output.status.success(), "{output:?}");
    let out = root.join("target/ripr/pr");
    let packet: serde_json::Value =
        serde_json::from_slice(&fs::read(out.join("repo-exposure.json"))?)?;
    assert_eq!(packet["status"], "incomplete", "{packet}");
    assert_eq!(packet["summary"]["routing_reason"], "analysis incomplete");
    assert!(fs::read_to_string(out.join("repo-exposure.md"))?.contains("Analysis was incomplete"));
    Ok(())
}
