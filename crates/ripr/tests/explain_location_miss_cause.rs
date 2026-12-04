//! #14077: a `file:line` selector that matches no finding says why.
//!
//! `ripr explain` and `ripr context --at` used to answer six different causes
//! with one sentence. Each cause the run can establish now has its own
//! clause, built from the run's finding list, its analyzed root and the
//! producer's outcome counts:
//!
//! - the file has a finding at another line: the finding lines are named;
//! - the text is not the path of a file from the analyzed root: the root is
//!   named, without claiming a file of that name is absent elsewhere;
//! - the file exists and has no finding: which reason applies to the named
//!   line (#15039), from the run's own changed-line set, with the run's
//!   changed-file, changed-line and candidate counts; a file the operator's
//!   configuration left out is named as such (#16250); an incomplete run
//!   says instead that the file may not have been analyzed.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

const CARGO_TOML: &str = "[package]\nname = \"lm\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
const OLD_SRC: &str = "pub fn price(qty: u32, unit: u32) -> u32 {\n    if qty > 10 {\n        qty * unit - 5\n    } else {\n        qty * unit\n    }\n}\n";
const NEW_SRC: &str = "pub fn price(qty: u32, unit: u32) -> u32 {\n    if qty >= 10 {\n        qty * unit - 5\n    } else {\n        qty * unit\n    }\n}\n// a trailing comment\n";
const TEST_SRC: &str =
    "use lm::price;\n#[test]\nfn small() {\n    assert_eq!(price(2, 3), 6);\n}\n";

const OTHER_LINE: &str = "No finding is at line";
const NO_FILE: &str = "is not the path of a file from the analyzed root";
const NO_FINDING_IN_FILE: &str = "exists, but this run has no finding anywhere in it";
const NOT_IN_DIFF: &str = "This run's diff changes no text line of that file";
const LINE_CHANGED: &str = "changed, but this run has no finding on it";
const LINE_NOT_CHANGED: &str = "is not a line this run's diff changed";
const ONLY_REMOVES: &str = "The diff only removes lines from that file";
const CONFIGURED_OUT: &str = "That file is left out by the configured";
const CLAUSES: [&str; 3] = [OTHER_LINE, NO_FILE, NO_FINDING_IN_FILE];

struct Repo(PathBuf);

impl Repo {
    /// One committed change: the predicate at `src/lib.rs:2` and a comment
    /// appended at `src/lib.rs:8`. `tests/t.rs` and `Cargo.toml` are unchanged.
    fn create() -> Result<Self, String> {
        Self::create_with(&[], &[])
    }

    /// [`Self::create`] plus extra files in the base commit and extra file
    /// contents in the change commit.
    fn create_with(base: &[(&str, &str)], change: &[(&str, &str)]) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-location-miss-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&root).map_err(|e| e.to_string())?;
        let repo = Self(root);
        std::fs::create_dir_all(repo.0.join("src")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(repo.0.join("tests")).map_err(|e| e.to_string())?;
        repo.write(".gitignore", "/target/\n")?;
        repo.write("Cargo.toml", CARGO_TOML)?;
        repo.write("src/lib.rs", OLD_SRC)?;
        repo.write("tests/t.rs", TEST_SRC)?;
        for (name, text) in base {
            repo.write(name, text)?;
        }
        repo.git(&["-c", "init.templateDir=", "init", "-q"])?;
        repo.git(&["config", "user.email", "t@example.com"])?;
        repo.git(&["config", "user.name", "t"])?;
        repo.git(&["config", "commit.gpgSign", "false"])?;
        repo.git(&["add", "-A"])?;
        repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "base"])?;
        repo.write("src/lib.rs", NEW_SRC)?;
        for (name, text) in change {
            repo.write(name, text)?;
        }
        repo.git(&["commit", "-q", "--no-gpg-sign", "-am", "change"])?;
        Ok(repo)
    }

    fn write(&self, name: &str, text: &str) -> Result<(), String> {
        std::fs::write(self.0.join(name), text).map_err(|e| e.to_string())
    }

    fn git(&self, args: &[&str]) -> Result<(), String> {
        let output = Command::new("git")
            .current_dir(&self.0)
            .args(args)
            .output()
            .map_err(|e| e.to_string())?;
        if output.status.success() {
            Ok(())
        } else {
            Err(format!(
                "git {args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            ))
        }
    }

    /// Exit code and combined output of one `ripr` run at the repository root.
    fn ripr(&self, args: &[&str]) -> Result<(Option<i32>, String), String> {
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(&self.0)
            .env("RIPR_QUIET", "1")
            .args(args)
            .output()
            .map_err(|e| e.to_string())?;
        Ok((
            output.status.code(),
            format!(
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ),
        ))
    }

    fn explain(&self, selector: &str) -> Result<(Option<i32>, String), String> {
        self.ripr(&["explain", "--base", "HEAD~1", selector])
    }

    fn context(&self, selector: &str) -> Result<(Option<i32>, String), String> {
        self.ripr(&["context", "--base", "HEAD~1", "--at", selector])
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _cleanup = std::fs::remove_dir_all(&self.0);
    }
}

/// Requires a miss (exit 2, the original sentence kept) carrying exactly the
/// one expected cause clause, or none when `expected` is `None`.
fn require_miss(
    label: &str,
    selector: &str,
    run: &(Option<i32>, String),
    expected: Option<&str>,
) -> Result<(), String> {
    let (code, text) = run;
    if *code != Some(2) {
        return Err(format!(
            "{label} {selector}: expected exit 2, got {code:?}: {text}"
        ));
    }
    if !text.contains(&format!("no finding matched {selector:?}")) {
        return Err(format!(
            "{label} {selector}: the miss sentence is gone: {text}"
        ));
    }
    for clause in CLAUSES {
        let wanted = expected == Some(clause);
        if text.contains(clause) != wanted {
            return Err(format!(
                "{label} {selector}: clause {clause:?} present={} but wanted={wanted}: {text}",
                !wanted
            ));
        }
    }
    Ok(())
}

fn require_absent(label: &str, text: &str, needles: &[&str]) -> Result<(), String> {
    match needles.iter().find(|needle| text.contains(**needle)) {
        Some(needle) => Err(format!("{label}: {needle:?} must not appear in:\n{text}")),
        None => Ok(()),
    }
}

fn require_contains(label: &str, text: &str, needle: &str) -> Result<(), String> {
    if text.contains(needle) {
        Ok(())
    } else {
        Err(format!("{label}: expected {needle:?} in: {text}"))
    }
}

#[test]
fn the_fixture_has_its_one_finding_at_the_changed_predicate() -> Result<(), String> {
    let repo = Repo::create()?;
    let (code, text) = repo.explain("src/lib.rs:2")?;
    if code != Some(0) {
        return Err(format!("src/lib.rs:2 must select the finding: {text}"));
    }
    require_contains("hit", &text, "qty >= 10")?;
    for clause in CLAUSES {
        if text.contains(clause) {
            return Err(format!("a hit carries no miss clause {clause:?}: {text}"));
        }
    }
    Ok(())
}

#[test]
fn a_miss_in_a_file_with_a_finding_names_the_finding_line() -> Result<(), String> {
    let repo = Repo::create()?;
    // An unchanged line, a changed comment line and a line past the end of
    // the file all sit in the file whose finding is at line 2.
    for (selector, line) in [
        ("src/lib.rs:3", 3),
        ("src/lib.rs:8", 8),
        ("src/lib.rs:999", 999),
    ] {
        for (label, run) in [
            ("explain", repo.explain(selector)?),
            ("context", repo.context(selector)?),
        ] {
            require_miss(label, selector, &run, Some(OTHER_LINE))?;
            require_contains(
                label,
                &run.1,
                &format!(
                    "No finding is at line {line}, but this run has a finding at another line of that file: it is at src/lib.rs:2. Retry with one of those locations"
                ),
            )?;
            require_contains(label, &run.1, "to list available finding ids")?;
        }
    }
    // A suffix spelling names the same file, as it does on a hit.
    let suffix = repo.explain("lib.rs:3")?;
    require_miss("explain", "lib.rs:3", &suffix, Some(OTHER_LINE))?;
    require_contains("explain", &suffix.1, "it is at src/lib.rs:2")
}

#[test]
fn a_miss_on_a_path_that_is_not_a_file_names_the_analyzed_root() -> Result<(), String> {
    let repo = Repo::create()?;
    for (label, run) in [
        ("explain", repo.explain("src/nope.rs:5")?),
        ("context", repo.context("src/nope.rs:5")?),
    ] {
        require_miss(label, "src/nope.rs:5", &run, Some(NO_FILE))?;
        require_contains(
            label,
            &run.1,
            "\"src/nope.rs\" is not the path of a file from the analyzed root `",
        )?;
        require_contains(label, &run.1, "give the file's path from that root")?;
    }
    // `tests/t.rs` exists and has no finding, so its bare name resolves to
    // nothing. The clause must not say the file is absent: it says the text
    // is not a path from the root and no finding file ends with it.
    let suffix = repo.explain("t.rs:4")?;
    require_miss("explain", "t.rs:4", &suffix, Some(NO_FILE))?;
    require_contains(
        "explain",
        &suffix.1,
        "no finding is in a file whose path ends with it",
    )?;
    if suffix.1.contains("No file exists") {
        return Err(format!(
            "a suffix must not be called a missing file: {}",
            suffix.1
        ));
    }
    // A directory is not a file location either.
    let directory = repo.explain("src:1")?;
    require_miss("explain", "src:1", &directory, Some(NO_FILE))
}

/// A file the diff does not touch: the miss says so instead of listing
/// every reason a line can have no finding (#15039).
#[test]
fn a_miss_in_a_file_outside_the_diff_says_the_file_is_not_in_it() -> Result<(), String> {
    let repo = Repo::create()?;
    // An unchanged test file and a file in no analyzed language.
    for selector in ["tests/t.rs:4", "Cargo.toml:1"] {
        for (label, run) in [
            ("explain", repo.explain(selector)?),
            ("context", repo.context(selector)?),
        ] {
            require_miss(label, selector, &run, Some(NO_FINDING_IN_FILE))?;
            require_contains(label, &run.1, NOT_IN_DIFF)?;
            require_absent(
                label,
                &run.1,
                &[LINE_CHANGED, LINE_NOT_CHANGED, ONLY_REMOVES],
            )?;
            require_contains(
                label,
                &run.1,
                "This run read 1 changed file(s) and 3 changed line(s), 1 of them candidate line(s) ripr considers",
            )?;
        }
    }
    Ok(())
}

/// A file the diff does touch, with no finding in it: the miss says whether
/// the named line is one the diff changed (#15039). `tests/t.rs` gains one
/// comment line, and `notes.txt` only loses one.
#[test]
fn a_miss_in_a_changed_file_says_whether_the_named_line_changed() -> Result<(), String> {
    let changed_test = format!("{TEST_SRC}// a note\n");
    let added_line = changed_test.lines().count();
    let repo = Repo::create_with(
        &[("notes.txt", "one\ntwo\nthree\n")],
        &[("tests/t.rs", &changed_test), ("notes.txt", "one\nthree\n")],
    )?;
    let changed = format!("tests/t.rs:{added_line}");
    // The same file spelled with an interior `.` and a doubled separator:
    // the diff names it `tests/t.rs`, and the miss must still find it.
    let dotted = format!("tests/./t.rs:{added_line}");
    let doubled = format!("tests//t.rs:{added_line}");
    let cases: [(&str, String, [&str; 3]); 5] = [
        (
            dotted.as_str(),
            format!("Line {added_line} changed, but this run has no finding on it"),
            [NOT_IN_DIFF, LINE_NOT_CHANGED, ONLY_REMOVES],
        ),
        (
            doubled.as_str(),
            format!("Line {added_line} changed, but this run has no finding on it"),
            [NOT_IN_DIFF, LINE_NOT_CHANGED, ONLY_REMOVES],
        ),
        // The comment line itself: changed, and not behavior ripr checks.
        (
            changed.as_str(),
            format!("Line {added_line} changed, but this run has no finding on it"),
            [NOT_IN_DIFF, LINE_NOT_CHANGED, ONLY_REMOVES],
        ),
        // Another line of that file: the changed line is named.
        (
            "tests/t.rs:1",
            format!(
                "Line 1 is not a line this run's diff changed (its one changed line is {added_line})"
            ),
            [NOT_IN_DIFF, LINE_CHANGED, ONLY_REMOVES],
        ),
        // A file that only lost a line has no changed line to name.
        (
            "notes.txt:1",
            "The diff only removes lines from that file, so line 1 is not a changed line"
                .to_string(),
            [NOT_IN_DIFF, LINE_CHANGED, LINE_NOT_CHANGED],
        ),
    ];
    for (selector, expected, absent) in &cases {
        for (label, run) in [
            ("explain", repo.explain(selector)?),
            ("context", repo.context(selector)?),
        ] {
            require_miss(label, selector, &run, Some(NO_FINDING_IN_FILE))?;
            require_contains(label, &run.1, expected)?;
            require_absent(label, &run.1, absent)?;
            require_absent(label, &run.1, &[CONFIGURED_OUT])?;
        }
    }
    // The one finding is still where it was, so the fixture's extra files
    // did not change what the run analyzed.
    let finding = repo.explain("src/lib.rs:2")?;
    if finding.0 != Some(0) {
        return Err(format!(
            "the finding at src/lib.rs:2 must still explain: {finding:?}"
        ));
    }
    Ok(())
}

/// A file the operator's own `generated_file_patterns` leaves out keeps the
/// run complete, and the miss names that setting rather than a line-level
/// reason (#16250). The excluded file holds the fixture's one modeled
/// predicate, so the reason is the configuration, not unmodeled code.
#[test]
fn a_miss_in_a_configured_excluded_file_names_the_setting() -> Result<(), String> {
    let repo = Repo::create_with(
        &[(
            "ripr.toml",
            "[languages.rust]\ngenerated_file_patterns = [\"src/lib.rs\"]\n",
        )],
        &[],
    )?;
    for selector in ["src/lib.rs:2", "src/./lib.rs:8"] {
        for (label, run) in [
            ("explain", repo.explain(selector)?),
            ("context", repo.context(selector)?),
        ] {
            require_miss(label, selector, &run, Some(NO_FINDING_IN_FILE))?;
            require_contains(
                label,
                &run.1,
                "That file is left out by the configured `[languages.rust] generated_file_patterns` in ripr.toml, so this run did not analyze it",
            )?;
            require_absent(
                label,
                &run.1,
                &[NOT_IN_DIFF, LINE_CHANGED, LINE_NOT_CHANGED, ONLY_REMOVES],
            )?;
        }
    }
    // An unchanged file in the same run keeps its own reason.
    let unchanged = repo.explain("tests/t.rs:4")?;
    require_contains("explain", &unchanged.1, NOT_IN_DIFF)?;
    require_absent("explain", &unchanged.1, &[CONFIGURED_OUT])
}

/// The preview-language branch hands its configured exclusions to the miss
/// the same way: a changed Python file that `[languages.python]
/// excluded_file_patterns` leaves out names that setting (#16250).
#[cfg(feature = "lang-python")]
#[test]
fn a_miss_in_a_python_file_the_configuration_excludes_names_the_setting() -> Result<(), String> {
    let repo = Repo::create_with(
        &[
            (
                "ripr.toml",
                "[languages]\nenabled = [\"rust\", \"python\"]\n\n[languages.python]\nexcluded_file_patterns = [\"tool.py\"]\n",
            ),
            (
                "tool.py",
                "def fee(n):\n    if n > 10:\n        return 5\n    return 0\n",
            ),
        ],
        &[(
            "tool.py",
            "def fee(n):\n    if n >= 10:\n        return 5\n    return 0\n",
        )],
    )?;
    for (label, run) in [
        ("explain", repo.explain("tool.py:2")?),
        ("context", repo.context("tool.py:2")?),
    ] {
        require_miss(label, "tool.py:2", &run, Some(NO_FINDING_IN_FILE))?;
        require_contains(
            label,
            &run.1,
            "That file is left out by the configured `[languages.python] excluded_file_patterns` in ripr.toml, so this run did not analyze it",
        )?;
        require_absent(
            label,
            &run.1,
            &[NOT_IN_DIFF, LINE_CHANGED, LINE_NOT_CHANGED, ONLY_REMOVES],
        )?;
    }
    Ok(())
}

/// An incomplete run may never have analyzed the file, so it must not give
/// the "nothing there to report" reason. Rust is switched off here, so the
/// changed `src/lib.rs` has no finding because it was not analyzed. A build
/// without the Python adapter rejects that `ripr.toml`, so the case needs it.
#[cfg(feature = "lang-python")]
#[test]
fn a_miss_in_an_incomplete_run_does_not_claim_the_file_was_analyzed() -> Result<(), String> {
    let repo = Repo::create()?;
    repo.write("ripr.toml", "[languages]\nenabled = [\"python\"]\n")?;
    for (label, run) in [
        ("explain", repo.explain("src/lib.rs:2")?),
        ("context", repo.context("src/lib.rs:2")?),
    ] {
        require_miss(label, "src/lib.rs:2", &run, Some(NO_FINDING_IN_FILE))?;
        require_contains(
            label,
            &run.1,
            "The analysis was incomplete, so that file may not have been analyzed",
        )?;
        for complete_only in ["ripr reports a finding only on", "This run read"] {
            if run.1.contains(complete_only) {
                return Err(format!(
                    "{label}: an incomplete run must not say {complete_only:?}: {}",
                    run.1
                ));
            }
        }
    }
    Ok(())
}

#[test]
fn ids_malformed_locations_and_paths_leaving_the_root_get_no_cause_clause() -> Result<(), String> {
    let repo = Repo::create()?;
    // `Cargo.toml` exists at the root, so `src/../Cargo.toml` would read as
    // an existing file if a path with `..` were probed; it is not.
    for selector in [
        "probe:not-a-real-id",
        "gap:not-a-real-gap",
        "0123456789abcdef",
        "src/lib.rs:02",
        "src/../Cargo.toml:1",
        "../outside.rs:1",
        "/etc/hostname:1",
    ] {
        let run = repo.explain(selector)?;
        require_miss("explain", selector, &run, None)?;
    }
    Ok(())
}

/// #14511: an extensionless file whose name is all digits is `file:line`,
/// not a column form, so it keeps its cause; a column form on an
/// extensionless file is left to the hint, which must then speak.
#[test]
fn digit_named_and_extensionless_files_still_get_a_cause_or_hint() -> Result<(), String> {
    let repo = Repo::create()?;
    repo.write("src/2024", "notes\n")?;
    repo.write("Makefile", "all:\n\ttrue\n")?;
    for (label, run) in [
        ("explain", repo.explain("src/2024:10")?),
        ("context", repo.context("src/2024:10")?),
    ] {
        require_miss(label, "src/2024:10", &run, Some(NO_FINDING_IN_FILE))?;
        require_contains(label, &run.1, "\"src/2024\" exists")?;
    }
    for (label, run) in [
        ("explain", repo.explain("Makefile:2:3")?),
        ("context", repo.context("Makefile:2:3")?),
    ] {
        require_miss(label, "Makefile:2:3", &run, None)?;
        require_contains(label, &run.1, "Selectors are file:line; drop the column.")?;
    }
    Ok(())
}

const EMPTY_RANGE: &str = "this range is empty and the committed listing names no ids";

/// #16522: with HEAD at the default comparison base the range is empty, so the
/// same-scope listing names no ids. `explain` and `context --at` name the same
/// last-commit retry `ripr check` prints, rooted at the explicit `--root`, and
/// that retry then lists the changed finding ids.
#[test]
fn empty_default_range_miss_names_the_last_commit_retry() -> Result<(), String> {
    let repo = Repo::create()?;
    repo.git(&["branch", "-m", "master"])?;
    let root = repo.0.display().to_string();
    for (label, args) in [
        (
            "explain",
            vec!["explain", "--root", &root, "probe:anything"],
        ),
        (
            "context",
            vec!["context", "--root", &root, "--at", "probe:anything"],
        ),
    ] {
        let run = repo.ripr(&args)?;
        require_miss(label, "probe:anything", &run, None)?;
        require_contains(label, &run.1, EMPTY_RANGE)?;
        let retry = emitted_retry(label, &run.1)?;
        let [check, root_flag, emitted_root, rest @ ..] = retry.as_slice() else {
            return Err(format!("{label}: short retry {retry:?}"));
        };
        // The producer renders the root with `/` separators on every host.
        if check != "check"
            || root_flag != "--root"
            || emitted_root.replace('\\', "/") != root.replace('\\', "/")
            || rest != ["--committed", "--base", "HEAD~1", "--format", "json"]
        {
            return Err(format!(
                "{label}: unexpected retry {retry:?} for root {root}"
            ));
        }
        // The named retry is runnable and lists the changed finding ids.
        let retry: Vec<&str> = retry.iter().map(String::as_str).collect();
        let listing = repo.ripr(&retry)?;
        require_contains(label, &listing.1, "\"id\": \"probe:")?;
    }
    Ok(())
}

/// The `ripr check ...` retry an empty-range miss names, split into argv.
fn emitted_retry(label: &str, text: &str) -> Result<Vec<String>, String> {
    let marker = "list its finding ids with `";
    let start = text
        .find(marker)
        .map(|at| at + marker.len())
        .ok_or_else(|| format!("{label}: no last-commit retry in: {text}"))?;
    let rest = &text[start..];
    let end = rest
        .find('`')
        .ok_or_else(|| format!("{label}: unterminated retry in: {text}"))?;
    let words =
        shell_words(&rest[..end]).ok_or_else(|| format!("{label}: unparsable retry in: {text}"))?;
    match words.split_first() {
        Some((program, args)) if program == "ripr" => Ok(args.to_vec()),
        _ => Err(format!("{label}: retry is not a ripr command: {text}")),
    }
}

/// Split one printed command into argv, decoding the producer's quoting: POSIX
/// single quotes (with `'\\''` for an interior quote) and the Windows console
/// form (double quotes, interior `""`). `None` on an unterminated quote.
fn shell_words(line: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\'' => {
                in_word = true;
                loop {
                    match chars.next()? {
                        '\'' => break,
                        other => word.push(other),
                    }
                }
            }
            '"' => {
                in_word = true;
                loop {
                    match chars.next()? {
                        '"' if chars.peek() == Some(&'"') => {
                            chars.next();
                            word.push('"');
                        }
                        '"' => break,
                        other => word.push(other),
                    }
                }
            }
            '\\' if chars.peek() == Some(&'\'') => {
                chars.next();
                in_word = true;
                word.push('\'');
            }
            ch if ch.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut word));
                    in_word = false;
                }
            }
            other => {
                in_word = true;
                word.push(other);
            }
        }
    }
    if in_word {
        words.push(word);
    }
    Some(words)
}

/// Each distinct `"id": "probe:..."` value in a JSON listing (a finding and
/// its probe carry the same id).
fn probe_ids(listing: &str) -> Vec<String> {
    let marker = "\"id\": \"probe:";
    listing
        .match_indices(marker)
        .filter_map(|(at, _)| {
            let value = &listing[at + "\"id\": \"".len()..];
            value.find('"').map(|end| value[..end].to_string())
        })
        .fold(Vec::new(), |mut ids, id| {
            if !ids.contains(&id) {
                ids.push(id);
            }
            ids
        })
}

/// #16522 review: an explicit `--committed` miss on a dirty working tree.
/// `--base HEAD~1` alone reads the working tree there, so the emitted retry
/// must carry `--committed`; executing it lists the committed predicate.
#[test]
fn dirty_worktree_committed_miss_retry_lists_the_committed_finding() -> Result<(), String> {
    let repo = Repo::create()?;
    repo.git(&["branch", "-m", "master"])?;
    let root = repo.0.display().to_string();
    let clean = repo.ripr(&[
        "check",
        "--root",
        &root,
        "--committed",
        "--base",
        "HEAD~1",
        "--format",
        "json",
    ])?;
    let committed: Vec<String> = probe_ids(&clean.1)
        .into_iter()
        .filter(|id| id.contains(":predicate:"))
        .collect();
    if committed.len() != 1 {
        return Err(format!(
            "fixture: expected one committed predicate id, got {committed:?} in: {}",
            clean.1
        ));
    }
    // An unstaged edit restores the old predicate.
    repo.write("src/lib.rs", OLD_SRC)?;
    let mode_dropped = repo.ripr(&[
        "check", "--root", &root, "--base", "HEAD~1", "--format", "json",
    ])?;
    if probe_ids(&mode_dropped.1).contains(&committed[0]) {
        return Err(format!(
            "fixture: `--base HEAD~1` without `--committed` should read the dirty working tree: {}",
            mode_dropped.1
        ));
    }
    for (label, args) in [
        (
            "explain",
            vec!["explain", "--root", &root, "--committed", "probe:anything"],
        ),
        (
            "context",
            vec![
                "context",
                "--root",
                &root,
                "--committed",
                "--at",
                "probe:anything",
            ],
        ),
    ] {
        let run = repo.ripr(&args)?;
        require_miss(label, "probe:anything", &run, None)?;
        require_contains(label, &run.1, EMPTY_RANGE)?;
        let retry = emitted_retry(label, &run.1)?;
        let retry: Vec<&str> = retry.iter().map(String::as_str).collect();
        let listing = repo.ripr(&retry)?;
        if !probe_ids(&listing.1).contains(&committed[0]) {
            return Err(format!(
                "{label}: emitted retry {retry:?} did not list {}: {}",
                committed[0], listing.1
            ));
        }
    }
    Ok(())
}

/// #16522 control: a nonempty range (explicit `--base HEAD~1`) keeps the
/// same-scope listing advice and gains no empty-range clause.
#[test]
fn nonempty_range_miss_keeps_the_same_scope_listing_only() -> Result<(), String> {
    let repo = Repo::create()?;
    repo.git(&["branch", "-m", "master"])?;
    for (label, run) in [
        ("explain", repo.explain("probe:anything")?),
        ("context", repo.context("probe:anything")?),
    ] {
        require_miss(label, "probe:anything", &run, None)?;
        if run.1.contains(EMPTY_RANGE) || run.1.contains("HEAD is at the comparison base") {
            return Err(format!(
                "{label}: nonempty range gained the clause: {}",
                run.1
            ));
        }
        require_contains(label, &run.1, "to list available finding ids")?;
    }
    Ok(())
}

/// The printed `ripr check ...` command after `marker` up to the closing
/// backtick (or end of line for an unquoted agent line), split into argv.
fn printed_check_command(label: &str, text: &str, marker: &str) -> Result<Vec<String>, String> {
    let start = text
        .find(marker)
        .map(|at| at + marker.len())
        .ok_or_else(|| format!("{label}: no `{marker}` in: {text}"))?;
    let rest = &text[start..];
    let end = rest
        .find(['`', '\n'])
        .ok_or_else(|| format!("{label}: unterminated command in: {text}"))?;
    let words = shell_words(&rest[..end])
        .ok_or_else(|| format!("{label}: unparsable command in: {text}"))?;
    match words.split_first() {
        Some((program, args))
            if program == "ripr" && args.first().map(String::as_str) == Some("check") =>
        {
            Ok(args.to_vec())
        }
        _ => Err(format!("{label}: not a ripr check command: {text}")),
    }
}

/// #17001: `ripr check --committed` on a dirty working tree, on the branch
/// that is its own comparison base, names a last-commit rerun. `--base HEAD~1`
/// alone reads that dirty tree, so the JSON scope route, the agent `stop=`
/// line and the human `Safe next action` must all carry `--committed`, and
/// running each printed command must list the committed finding.
#[test]
fn dirty_worktree_committed_check_scope_route_keeps_committed() -> Result<(), String> {
    let repo = Repo::create()?;
    repo.git(&["branch", "-m", "master"])?;
    let root = repo.0.display().to_string();
    let clean = repo.ripr(&[
        "check",
        "--root",
        &root,
        "--committed",
        "--base",
        "HEAD~1",
        "--format",
        "json",
    ])?;
    let committed: Vec<String> = probe_ids(&clean.1)
        .into_iter()
        .filter(|id| id.contains(":predicate:"))
        .collect();
    if committed.len() != 1 {
        return Err(format!(
            "fixture: expected one committed predicate id, got {committed:?} in: {}",
            clean.1
        ));
    }
    // An unstaged edit restores the old predicate.
    repo.write("src/lib.rs", OLD_SRC)?;

    let json = repo.ripr(&["check", "--root", &root, "--committed", "--format", "json"])?;
    let stdout = json.1.as_str();
    let start = stdout
        .find('{')
        .ok_or_else(|| format!("json: no object in: {stdout}"))?;
    let end = stdout
        .rfind('}')
        .ok_or_else(|| format!("json: no object in: {stdout}"))?;
    let object = stdout
        .get(start..=end)
        .ok_or_else(|| format!("json: no object in: {stdout}"))?;
    let value: serde_json::Value =
        serde_json::from_str(object).map_err(|e| format!("json: {e}: {stdout}"))?;
    let route = value
        .pointer("/canonical_next_action/stop/scope_route")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| format!("json: no stop.scope_route in: {stdout}"))?;
    let route_args = printed_check_command("json", &format!("{route}`"), "")?;

    let agent = repo.ripr(&["check", "--root", &root, "--committed", "--format", "agent"])?;
    let agent_args = printed_check_command("agent", &agent.1, "to check the last commit run `")?;

    let human = repo.ripr(&["check", "--root", &root, "--committed"])?;
    let human_args = printed_check_command("human", &human.1, "to check the last commit run `")?;

    for (label, args) in [
        ("json", route_args),
        ("agent", agent_args),
        ("human", human_args),
    ] {
        if !args.iter().any(|arg| arg == "--committed") {
            return Err(format!(
                "{label}: last-commit route drops --committed: {args:?}"
            ));
        }
        let mut run: Vec<&str> = args.iter().map(String::as_str).collect();
        if let Some(at) = run.iter().position(|arg| *arg == "--format") {
            run.truncate(at);
        }
        run.extend(["--format", "json"]);
        let listing = repo.ripr(&run)?;
        if !probe_ids(&listing.1).contains(&committed[0]) {
            return Err(format!(
                "{label}: printed route {run:?} did not list {}: {}",
                committed[0], listing.1
            ));
        }
    }
    Ok(())
}
