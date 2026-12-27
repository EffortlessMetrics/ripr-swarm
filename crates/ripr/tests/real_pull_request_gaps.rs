//! #21212: ripr reported 451 findings on 30 real pull requests, and 12 of
//! them named a change that no test in the project catches. Each one is kept
//! here as a small authored case with the same shape, so a rule that removes
//! unhelpful findings cannot also remove these.
//!
//! The cases live in the labelled verdict corpora
//! (`fixtures/{rust,python,typescript}-verdict-corpus/cases/real-*.json`),
//! where a real test run shows that the wrong change passes. The corpus also
//! accepts a "cannot tell" answer; this test is stricter for the eight findings
//! that ripr reads as `weakly_exposed` or `reachable_unrevealed`. Seven of them
//! must also stay free of a named static limit, which would make them read
//! "cannot tell" too.

#![cfg(all(
    feature = "lang-rust",
    feature = "lang-python",
    feature = "lang-typescript"
))]

use ripr::app::check_workspace_with_config;
use ripr::config::RiprConfig;
use ripr::domain::{LanguageId, SourceCurrentness};
use ripr::{CheckInput, ExposureClass};
use std::path::{Path, PathBuf};

/// What ripr must still say about the changed line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Must {
    /// Report it as a gap: reached, and nothing checks the changed value.
    ReportGap,
    /// The same, but the finding may name a static limit, as it does today.
    ReportGapWithLimit,
    /// Report it, and not as noticed by a test. ripr finds no test that
    /// reaches these owners, so the class may improve but not disappear.
    Report,
}

struct Case {
    id: &'static str,
    corpus: &'static str,
    subject: &'static str,
    file: &'static str,
    /// The changed line, trimmed, as the case's diff adds it.
    line: &'static str,
    must: Must,
}

const fn rust(id: &'static str, subject: &'static str, line: &'static str) -> Case {
    Case {
        id,
        corpus: "rust-verdict-corpus",
        subject,
        file: "src/set.rs",
        line,
        must: Must::ReportGap,
    }
}

const fn route(id: &'static str, line: &'static str) -> Case {
    Case {
        file: "src/lib.rs",
        ..rust(id, "authored-real-route-prefix", line)
    }
}

const fn python(id: &'static str, line: &'static str) -> Case {
    Case {
        corpus: "python-verdict-corpus",
        file: "settings_refs/replace.py",
        must: Must::Report,
        ..rust(id, "authored-py-real-section-reference", line)
    }
}

const fn typescript(
    id: &'static str,
    subject: &'static str,
    file: &'static str,
    line: &'static str,
) -> Case {
    Case {
        corpus: "typescript-verdict-corpus",
        file,
        ..rust(id, subject, line)
    }
}

const ORDERED_SET: &str = "authored-real-ordered-set";
const SAVED_RELOAD: &str = "authored-ts-real-saved-reload";

const CASES: [Case; 12] = [
    route(
        "real-route-prefix-text-before-capture",
        "before.bytes().all(|byte| bytes.next() == Some(byte))",
    ),
    route(
        "real-route-prefix-text-after-capture",
        "&& after.bytes().rev().all(|byte| bytes.next_back() == Some(byte))",
    ),
    // ripr says that no test reaches this line, which is right.
    Case {
        must: Must::Report,
        ..rust(
            "real-ordered-set-default-order",
            ORDERED_SET,
            "self.select_nth_by(index, |v1, v2| v1.cmp(v2))",
        )
    },
    rust(
        "real-ordered-set-comparator-arguments",
        ORDERED_SET,
        ".select_nth_by(index, |v1, _, v2, _| compare(v1, v2));",
    ),
    // Both comparators start on a `(` line, so each of these two checks both.
    rust("real-ordered-set-comparator-parts", ORDERED_SET, "("),
    rust("real-ordered-set-sort-key-parts", ORDERED_SET, "("),
    python(
        "real-section-reference-only-in-commands",
        "and self.command",
    ),
    python("real-section-reference-needs-a-chain", "and chain"),
    python(
        "real-section-reference-from-a-command",
        "and chain[-1].endswith(\".command\")",
    ),
    typescript(
        "real-saved-reload-overtaken-error",
        SAVED_RELOAD,
        "src/saved.ts",
        "if (currentVersion !== loadVersion) {",
    ),
    typescript(
        "real-saved-reload-rejects-on-throw",
        SAVED_RELOAD,
        "src/saved.ts",
        "return Promise.reject(error)",
    ),
    Case {
        must: Must::ReportGapWithLimit,
        ..typescript(
            "real-list-difference-negative-zero",
            "authored-ts-real-list-difference",
            "src/inOneListBy.ts",
            "result.push(positiveZero(entry.value));",
        )
    },
];

fn read(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|error| format!("read {}: {error}", path.display()))
}

fn copy_subject(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|error| error.to_string())?;
    for entry in std::fs::read_dir(from).map_err(|error| format!("{}: {error}", from.display()))? {
        let path = entry.map_err(|error| error.to_string())?.path();
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| format!("{} has no UTF-8 name", path.display()))?;
        // The corpus stores Rust sources as `.rs.txt`.
        let name = if name.ends_with(".rs.txt") {
            name.trim_end_matches(".txt")
        } else {
            name
        };
        if path.is_dir() {
            copy_subject(&path, &to.join(name))?;
        } else {
            std::fs::write(to.join(name), read(&path)?).map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

/// Applies the unified `diff` under `root` and returns the lines it adds to
/// `file`, as (line number, trimmed text). Every context and removed line must
/// match, so a stale diff fails here.
fn apply(root: &Path, diff: &str, file: &str) -> Result<Vec<(usize, String)>, String> {
    let mut added = Vec::new();
    for patch in diff.split("diff --git ").skip(1) {
        let mut lines = patch.lines();
        let path = lines
            .find_map(|line| line.strip_prefix("+++ b/"))
            .ok_or("a file patch has no `+++ b/` line")?;
        let old = read(&root.join(path))?;
        let old: Vec<&str> = old.lines().collect();
        let mut new: Vec<&str> = Vec::new();
        let mut at = 0;
        for line in lines {
            if let Some(header) = line.strip_prefix("@@ -") {
                let start = header
                    .split([',', ' '])
                    .next()
                    .and_then(|start| start.parse::<usize>().ok())
                    .and_then(|start| start.checked_sub(1))
                    .ok_or_else(|| format!("bad hunk header `{line}`"))?;
                new.extend(old.get(at..start).ok_or("hunk is out of range")?);
                at = start;
            } else if let Some(text) = line.strip_prefix('+') {
                new.push(text);
                if path == file {
                    added.push((new.len(), text.trim().to_string()));
                }
            } else {
                let text = line.get(1..).unwrap_or_default();
                if old.get(at) != Some(&text) {
                    return Err(format!("{path}:{} is not `{text}`", at + 1));
                }
                if line.starts_with(' ') {
                    new.push(text);
                }
                at += 1;
            }
        }
        new.extend(old.get(at..).ok_or("hunk is out of range")?);
        std::fs::write(root.join(path), new.join("\n") + "\n")
            .map_err(|error| error.to_string())?;
    }
    Ok(added)
}

/// A finding's class, and whether the finding names a static limit.
type Found = (ExposureClass, bool);

/// The findings on each added line that reads `case.line`.
fn found(case: &Case) -> Result<Vec<Vec<Found>>, String> {
    let corpus = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(case.corpus);
    let scratch = tempfile::tempdir().map_err(|error| error.to_string())?;
    let root = scratch.path().join("project");
    copy_subject(&corpus.join("subjects").join(case.subject), &root)?;
    let diff_file = corpus.join("cases").join(format!("{}.diff", case.id));
    let added = apply(&root, &read(&diff_file)?, case.file)?;
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::Rust, LanguageId::Python, LanguageId::TypeScript];
    let report = check_workspace_with_config(
        CheckInput {
            root: root.clone(),
            diff_file: Some(diff_file),
            ..CheckInput::default()
        },
        &config,
    )?;
    let anchors: Vec<usize> = added
        .iter()
        .filter(|(_, text)| text == case.line)
        .map(|(line, _)| *line)
        .collect();
    if anchors.is_empty() {
        return Err(format!("the diff does not add `{}`", case.line));
    }
    Ok(anchors
        .into_iter()
        .map(|line| {
            report
                .findings
                .iter()
                .filter(|finding| {
                    // A Python condition over several lines is one finding on
                    // its first line, with every part in the expression. So
                    // the three Python cases stand on one finding, and this
                    // fails when it is lost or leaves out a part.
                    let joined = case.corpus == "python-verdict-corpus"
                        && finding.probe.location.line < line
                        && finding
                            .probe
                            .expression
                            .lines()
                            .any(|part| part.trim() == case.line);
                    (finding.probe.location.line == line || joined)
                        && finding.probe.location.file.ends_with(case.file)
                        // A removed line can share the number of an added one.
                        && finding.source_currentness == SourceCurrentness::CandidateCurrent
                })
                .map(|finding| (finding.class.clone(), finding.static_limit_kind.is_some()))
                .collect()
        })
        .collect())
}

fn still_reported(found: &[Found], must: Must) -> bool {
    let gap = |limit_allowed: bool| {
        found.iter().any(|(class, limited)| {
            matches!(
                class,
                ExposureClass::WeaklyExposed | ExposureClass::ReachableUnrevealed
            ) && (limit_allowed || !limited)
        })
    };
    let noticed = found
        .iter()
        .any(|(class, _)| *class == ExposureClass::Exposed);
    match must {
        Must::ReportGap => gap(false),
        Must::ReportGapWithLimit => gap(true),
        Must::Report => gap(true) || (!found.is_empty() && !noticed),
    }
}

#[test]
fn useful_findings_from_real_pull_requests_are_still_reported() -> Result<(), String> {
    let mut lost = Vec::new();
    for case in &CASES {
        for found in found(case).map_err(|error| format!("{}: {error}", case.id))? {
            if !still_reported(&found, case.must) {
                lost.push(format!(
                    "{} (`{}` in {}): expected {:?}, got {found:?}",
                    case.id, case.line, case.file, case.must
                ));
            }
        }
    }
    if lost.is_empty() {
        return Ok(());
    }
    Err(format!(
        "ripr no longer reports a change that no test catches (#21212):\n{}",
        lost.join("\n")
    ))
}

#[test]
fn a_missing_or_credited_finding_counts_as_lost() {
    for must in [Must::ReportGap, Must::ReportGapWithLimit, Must::Report] {
        assert!(!still_reported(&[], must));
        assert!(!still_reported(&[(ExposureClass::Exposed, false)], must));
        assert!(still_reported(
            &[(ExposureClass::WeaklyExposed, false)],
            must
        ));
        assert!(still_reported(
            &[(ExposureClass::ReachableUnrevealed, false)],
            must
        ));
        for unknown in [
            ExposureClass::InfectionUnknown,
            ExposureClass::PropagationUnknown,
            ExposureClass::StaticUnknown,
        ] {
            assert_eq!(
                still_reported(&[(unknown, false)], must),
                must == Must::Report
            );
        }
        // With a named static limit, a gap reads "cannot tell".
        assert_eq!(
            still_reported(&[(ExposureClass::WeaklyExposed, true)], must),
            must != Must::ReportGap
        );
        assert_eq!(
            still_reported(&[(ExposureClass::NoStaticPath, false)], must),
            must == Must::Report
        );
    }
}
