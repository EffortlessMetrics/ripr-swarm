//! `ripr gate check` reaches the decision the generated CI packet reaches
//! (#21568): an incomplete analysis is not a pass in either route, and a
//! complete one is not turned into a failure.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

const DECISION: &str = "target/ripr/reports/gate-decision.json";

struct Repo(PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        // Best effort: a leftover temporary directory fails no assertion.
        drop(std::fs::remove_dir_all(&self.0));
    }
}

fn git(root: &Path, args: &[&str]) -> Result<(), String> {
    let output = Command::new("git")
        .current_dir(root)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .map_err(|err| format!("run git {args:?}: {err}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!("git {args:?}: {output:?}"))
    }
}

fn write(root: &Path, path: &str, text: &str) -> Result<(), String> {
    let target = root.join(path);
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|err| format!("mkdir for {path}: {err}"))?;
    }
    std::fs::write(target, text).map_err(|err| format!("write {path}: {err}"))
}

const LIB_BASE: &str = "pub fn over(a: i32) -> bool {\n    a > 10\n}\n";
const TESTS: &str = "use r::over;\n#[test]\nfn t() {\n    assert!(over(20));\n    assert!(over(10));\n    assert!(!over(9));\n}\n";
/// The base commit's tests probe one value, so the boundary change is a gap.
const WEAK_TESTS: &str = "use r::over;\n#[test]\nfn t() {\n    assert!(over(50));\n}\n";

/// A repository with a `main` base and one commit on `pr` that applies `head`.
fn repo(label: &str, config: Option<&str>, head: &[(&str, &str)]) -> Result<Repo, String> {
    repo_over(label, config, &[], head)
}

/// [`repo`] with more files in the base commit.
fn repo_over(
    label: &str,
    config: Option<&str>,
    base: &[(&str, &str)],
    head: &[(&str, &str)],
) -> Result<Repo, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|err| format!("clock: {err}"))?
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ripr-gate-matches-ci-{label}-{stamp}-{}-{}",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|err| format!("mkdir: {err}"))?;
    let repo = Repo(root);
    let root = &repo.0;
    write(
        root,
        "Cargo.toml",
        "[package]\nname = \"r\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    write(root, "src/lib.rs", LIB_BASE)?;
    write(root, "tests/t.rs", WEAK_TESTS)?;
    write(root, "scripts/x.py", "def over(a):\n    return a > 10\n")?;
    write(root, ".gitignore", "target/\n")?;
    if let Some(config) = config {
        write(root, "ripr.toml", config)?;
    }
    for (path, text) in base {
        write(root, path, text)?;
    }
    git(root, &["init", "-q", "--initial-branch=main"])?;
    git(root, &["add", "-A"])?;
    git(root, &["commit", "-q", "-m", "base"])?;
    git(root, &["update-ref", "refs/remotes/origin/main", "HEAD"])?;
    git(root, &["checkout", "-q", "-b", "pr"])?;
    for (path, text) in head {
        write(root, path, text)?;
    }
    git(root, &["add", "-A"])?;
    git(root, &["commit", "-q", "-m", "pr"])?;
    Ok(repo)
}

fn ripr(root: &Path, args: &[&str]) -> Result<Output, String> {
    ripr_with(root, args, &[("RIPR_GATE_MODE", "acknowledgeable")])
}

fn ripr_with(root: &Path, args: &[&str], env: &[(&str, &str)]) -> Result<Output, String> {
    Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(args)
        .envs(env.iter().copied())
        .env("GITHUB_EVENT_NAME", "pull_request")
        .env("GITHUB_BASE_REF", "main")
        .env_remove("GITHUB_STEP_SUMMARY")
        .env_remove("GITHUB_OUTPUT")
        .output()
        .map_err(|err| format!("run ripr {args:?}: {err}"))
}

struct Decision {
    exit: Option<i32>,
    status: String,
    decisions: usize,
    /// Warnings and config errors, as one searchable text.
    said: String,
    stderr: String,
}

const MODES: [&str; 4] = [
    "visible-only",
    "acknowledgeable",
    "baseline-check",
    "calibrated-gate",
];

fn decision(root: &Path, args: &[&str], env: &[(&str, &str)]) -> Result<Decision, String> {
    drop(std::fs::remove_dir_all(root.join("target")));
    let output = ripr_with(root, args, env)?;
    let text = std::fs::read_to_string(root.join(DECISION))
        .map_err(|err| format!("read decision after {args:?}: {err}; {output:?}"))?;
    let value: serde_json::Value =
        serde_json::from_str(&text).map_err(|err| format!("decision JSON: {err}"))?;
    Ok(Decision {
        exit: output.status.code(),
        status: value["status"].as_str().unwrap_or_default().to_string(),
        decisions: value["decisions"].as_array().map_or(0, Vec::len),
        said: format!("{} {}", value["warnings"], value["config_errors"]),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

/// The local decision and the CI packet's, for the same committed change.
fn both(repo: &Repo, mode: &str, extra: &[(&str, &str)]) -> Result<[Decision; 2], String> {
    write(
        &repo.0,
        "empty-baseline.json",
        r#"{"schema_version":"0.1","tool":"ripr","kind":"gate_baseline","entries":[]}"#,
    )?;
    let baseline =
        matches!(mode, "baseline-check" | "calibrated-gate").then_some("empty-baseline.json");
    let mut local = vec!["gate", "check", "--base", "origin/main", "--mode", mode];
    let mut env = vec![("RIPR_GATE_MODE", mode)];
    env.extend_from_slice(extra);
    if let Some(path) = baseline {
        local.extend(["--baseline", path]);
        env.push(("RIPR_GATE_BASELINE", path));
    }
    let local = decision(&repo.0, &local, &env)?;
    let ci = decision(
        &repo.0,
        &[
            "reports",
            "ci-packet",
            "--root",
            ".",
            "--step",
            "Run RIPR PR guidance report",
            "--step",
            "Evaluate RIPR gate decision",
        ],
        &env,
    )?;
    Ok([local, ci])
}

const GAP: &str = "pub fn over(a: i32) -> bool {\n    a >= 10\n}\n";
const PY: &str = "def over(a):\n    return a >= 10\n";
const PY_ON: &str = "[languages]\nenabled = [\"rust\", \"python\"]\n";
const TS_ON: &str = "[languages]\nenabled = [\"rust\", \"typescript\"]\n";
const RUST_ONLY: &str = "[languages]\nenabled = [\"rust\"]\n";

/// Exit, status and whether decisions were kept, per mode in [`MODES`] order.
type Expected = [(i32, &'static str, bool); 4];

/// A gap and nothing else that blocks: calibrated-gate blocks on calibration
/// evidence only.
const BLOCKS_GAP: Expected = [
    (0, "advisory", true),
    (3, "blocked", true),
    (3, "blocked", true),
    (0, "advisory", true),
];
const BLOCKS_GAP_AND_UNANALYZED: Expected = [
    (0, "advisory", true),
    (3, "blocked", true),
    (3, "blocked", true),
    (3, "blocked", true),
];
/// A changed file nobody analyzed blocks in every mode but visible-only.
const UNANALYZED: Expected = [
    (0, "advisory", false),
    (3, "blocked", false),
    (3, "blocked", false),
    (3, "blocked", false),
];
/// [`WARN_ONLY`] and [`UNANALYZED`] where the preview adapter still lists a
/// candidate of its own.
const WARN_WITH_CANDIDATE: Expected = [
    (0, "advisory", true),
    (0, "advisory", true),
    (0, "advisory", true),
    (0, "advisory", true),
];
const UNANALYZED_WITH_CANDIDATE: Expected = [
    (0, "advisory", true),
    (3, "blocked", true),
    (3, "blocked", true),
    (3, "blocked", true),
];
const WARN_ONLY: Expected = [
    (0, "advisory", false),
    (0, "advisory", false),
    (0, "advisory", false),
    (0, "advisory", false),
];
const UNUSABLE: Expected = [
    (2, "config_error", false),
    (2, "config_error", false),
    (2, "config_error", false),
    (2, "config_error", false),
];

struct Case {
    name: &'static str,
    config: Option<&'static str>,
    base: &'static [(&'static str, &'static str)],
    change: &'static [(&'static str, &'static str)],
    env: &'static [(&'static str, &'static str)],
    expected: Expected,
    says: &'static str,
}

fn check_cases(cases: &[Case]) -> Result<(), String> {
    for case in cases {
        let repo = repo_over(case.name, case.config, case.base, case.change)?;
        for (mode, (exit, status, kept)) in MODES.into_iter().zip(case.expected) {
            for (route, decision) in ["gate check", "ci-packet"]
                .into_iter()
                .zip(both(&repo, mode, case.env)?)
            {
                let label = format!("{} {mode} {route}: {}", case.name, decision.said);
                assert_eq!(decision.exit, Some(exit), "{label}");
                assert_eq!(decision.status, status, "{label}");
                assert_eq!(decision.decisions > 0, kept, "{label}");
                assert!(decision.said.contains(case.says), "{label}");
                // What was not judged is on stderr too.
                if route == "gate check" && decision.said.contains("analysis_outcome lists") {
                    assert!(
                        decision
                            .stderr
                            .contains("ripr gate: analysis_outcome lists"),
                        "{label}: {}",
                        decision.stderr
                    );
                }
            }
        }
    }
    Ok(())
}

const LEFT_OUT: &str = "left out by design or configuration";
const LIMITED: &str = "limits on the evidence from unchanged files or test conditions";
const COULD_NOT: &str = "could not analyze";

/// A file ripr leaves out by design or configuration is named, keeps the Rust
/// decisions and never blocks.
#[test]
fn a_change_left_out_of_scope_keeps_the_decisions_for_the_rest() -> Result<(), String> {
    check_cases(&[
        Case {
            name: "gap-and-go",
            config: None,
            base: &[],
            change: &[
                ("src/lib.rs", GAP),
                ("m.go", "package m\nfunc F() int { return 1 }\n"),
            ],
            env: &[],
            expected: BLOCKS_GAP,
            says: "Go: 1): m.go",
        },
        Case {
            name: "shell-only",
            config: None,
            base: &[],
            change: &[("s.sh", "echo 2\n")],
            env: &[],
            expected: WARN_ONLY,
            says: "s.sh",
        },
        Case {
            name: "python-off-and-gap",
            config: Some(RUST_ONLY),
            base: &[],
            change: &[("src/lib.rs", GAP), ("scripts/x.py", PY)],
            env: &[],
            expected: BLOCKS_GAP,
            says: "python changed 1 file(s), but the preview adapter was not enabled",
        },
        Case {
            name: "python-off-only",
            config: Some(RUST_ONLY),
            base: &[],
            change: &[("scripts/x.py", PY)],
            env: &[],
            expected: WARN_ONLY,
            says: LEFT_OUT,
        },
        // review-comments still judges the Rust seams, and the warning does
        // not say otherwise.
        Case {
            name: "rust-excluded-and-gap",
            config: Some("[languages]\nenabled = [\"python\"]\n"),
            base: &[],
            change: &[("src/lib.rs", GAP)],
            env: &[],
            expected: BLOCKS_GAP,
            says: LEFT_OUT,
        },
        Case {
            name: "generated-only",
            config: None,
            base: &[],
            change: &[(
                "src/g.rs",
                "// @generated\npub fn g(a: u8) -> bool {\n    a > 1\n}\n",
            )],
            env: &[],
            expected: WARN_ONLY,
            says: "src/g.rs",
        },
        Case {
            name: "configured-pattern",
            config: Some("[languages.rust]\ngenerated_file_patterns = [\"src/**\"]\n"),
            base: &[],
            change: &[("src/lib.rs", GAP)],
            env: &[],
            expected: WARN_ONLY,
            says: "generated_file_patterns",
        },
    ])
}

/// A changed file in an enabled language that could not be analyzed blocks.
#[test]
fn a_file_that_could_not_be_analyzed_is_not_a_pass() -> Result<(), String> {
    const NESTED: &str = concat!(
        "pub fn over(a: i32) -> bool {\n    a >= 10\n}\n",
        "pub const DEEP: u64 = ",
        "((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((",
        "((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((",
        "((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((",
        "((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((",
        "((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((",
        "1",
        "))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))",
        "))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))",
        "))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))",
        "))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))",
        "))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))",
        ";\n"
    );
    check_cases(&[
        Case {
            name: "typescript-syntax-and-gap",
            config: Some(TS_ON),
            base: &[],
            change: &[
                ("src/lib.rs", GAP),
                ("y.ts", "export function f(a: number) { return a >= ;\n"),
            ],
            env: &[],
            expected: BLOCKS_GAP_AND_UNANALYZED,
            says: COULD_NOT,
        },
        // The packet renders this one from the gap ledger.
        Case {
            name: "typescript-syntax-only",
            config: Some(TS_ON),
            base: &[],
            change: &[("y.ts", "export function f(a: number) { return a >= ;\n")],
            env: &[],
            expected: UNANALYZED_WITH_CANDIDATE,
            says: COULD_NOT,
        },
        Case {
            name: "python-syntax-and-gap",
            config: Some(PY_ON),
            base: &[],
            change: &[("src/lib.rs", GAP), ("x.py", "def f(a:\n    return a\n")],
            env: &[],
            expected: BLOCKS_GAP_AND_UNANALYZED,
            says: COULD_NOT,
        },
        Case {
            name: "rust-parse",
            config: None,
            base: &[],
            change: &[("src/lib.rs", "pub fn over(a: i32) -> bool {\n    a >= \n")],
            env: &[],
            expected: UNANALYZED,
            says: "src/lib.rs",
        },
        // Only removed lines: the file is still a changed one.
        Case {
            name: "rust-parse-by-removal",
            config: None,
            base: &[],
            change: &[("src/lib.rs", "pub fn over(a: i32) -> bool {\n    a > 10\n")],
            env: &[],
            expected: UNANALYZED,
            says: "src/lib.rs",
        },
        Case {
            name: "rust-nesting",
            config: None,
            base: &[],
            change: &[("src/lib.rs", NESTED)],
            env: &[],
            expected: UNANALYZED,
            says: "src/lib.rs",
        },
        Case {
            name: "lfs-pointer",
            config: None,
            base: &[],
            change: &[(
                "src/big.rs",
                concat!(
                    "version https://git-lfs.github.com/spec/v1\n",
                    "oid sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n",
                    "size 12\n"
                ),
            )],
            env: &[],
            expected: UNANALYZED,
            says: "src/big.rs",
        },
    ])
}

/// A limitation that is not about a changed file warns and never blocks.
#[test]
fn a_limit_outside_the_changed_files_never_blocks() -> Result<(), String> {
    check_cases(&[
        Case {
            name: "unchanged-conditional-test",
            config: Some(TS_ON),
            base: &[
                ("y.ts", "export function f(a: number) { return a > 1; }\n"),
                (
                    "y.test.ts",
                    "import { f } from './y';\ntest('t', () => { if (process.env.X) { expect(f(1)).toBe(true); } });\n",
                ),
            ],
            change: &[("y.ts", "export function f(a: number) { return a >= 1; }\n")],
            env: &[],
            expected: WARN_WITH_CANDIDATE,
            says: LIMITED,
        },
        Case {
            name: "stray-manifest",
            config: None,
            base: &[("vendor_tpl/Cargo.toml", "[package\n")],
            change: &[("src/lib.rs", GAP)],
            env: &[],
            expected: BLOCKS_GAP,
            says: LIMITED,
        },
        Case {
            name: "unchanged-over-the-parse-budget",
            config: None,
            base: &[(
                "src/deep.rs",
                concat!(
                    "pub const DEEP: u64 = ",
                    "((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((",
                    "((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((",
                    "((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((",
                    "((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((",
                    "((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((",
                    "1",
                    "))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))",
                    "))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))",
                    "))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))",
                    "))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))",
                    "))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))",
                    ";\n"
                ),
            )],
            change: &[("src/lib.rs", GAP)],
            env: &[],
            expected: BLOCKS_GAP,
            says: "outside the diff",
        },
    ])
}

/// The waiver label lifts the block in acknowledgeable mode, as for a gap, and
/// the warning says so.
#[test]
fn the_waiver_label_acknowledges_a_file_that_could_not_be_analyzed() -> Result<(), String> {
    let repo = repo(
        "waived",
        None,
        &[("src/lib.rs", "pub fn over(a: i32) -> bool {\n    a >= \n")],
    )?;
    for (mode, exit) in [("acknowledgeable", 0), ("baseline-check", 3)] {
        write(
            &repo.0,
            "empty-baseline.json",
            r#"{"schema_version":"0.1","tool":"ripr","kind":"gate_baseline","entries":[]}"#,
        )?;
        let decision = decision(
            &repo.0,
            &[
                "gate",
                "check",
                "--base",
                "origin/main",
                "--mode",
                mode,
                "--baseline",
                "empty-baseline.json",
                "--label",
                "ripr-waive",
            ],
            &[],
        )?;
        assert_eq!(decision.exit, Some(exit), "{mode}: {}", decision.said);
        assert_eq!(
            decision.said.contains("label `ripr-waive` acknowledges"),
            mode == "acknowledgeable",
            "{mode}: {}",
            decision.said
        );
    }
    Ok(())
}

/// Controls: complete analyses are unchanged, and an unusable one stays a
/// `config_error`.
#[test]
fn complete_and_unusable_analyses_read_as_before() -> Result<(), String> {
    check_cases(&[
        Case {
            name: "complete-gap",
            config: None,
            base: &[],
            change: &[("src/lib.rs", GAP)],
            env: &[],
            expected: BLOCKS_GAP,
            says: "",
        },
        Case {
            name: "complete-clean",
            config: None,
            base: &[],
            change: &[("src/lib.rs", GAP), ("tests/t.rs", TESTS)],
            env: &[],
            expected: [
                (0, "advisory", false),
                (0, "pass", false),
                (0, "pass", false),
                (0, "pass", false),
            ],
            says: "",
        },
        Case {
            name: "conflict-markers",
            config: None,
            base: &[],
            change: &[(
                "src/lib.rs",
                "<<<<<<< a\npub fn a() {}\n=======\npub fn b() {}\n>>>>>>> b\n",
            )],
            env: &[],
            expected: UNUSABLE,
            says: "unsupported_input",
        },
        Case {
            name: "oversized",
            config: None,
            base: &[],
            change: &[(
                "src/lib.rs",
                "pub fn over(a: i32) -> bool {\n    a >= 10\n}\npub fn one() -> u8 {\n    1\n}\n",
            )],
            env: &[("RIPR_PARTIAL_DIFF_LINE_BUDGET", "1")],
            expected: UNUSABLE,
            says: "analysis is unusable",
        },
    ])
}

/// The packet renders a preview-only pull request from the gap ledger
/// (#17926); gate check takes the same route.
#[test]
fn a_preview_only_change_reads_the_same_guidance_locally() -> Result<(), String> {
    let repo = repo("preview", Some(PY_ON), &[("scripts/x.py", PY)])?;
    let [local, ci] = both(&repo, "acknowledgeable", &[])?;
    assert_eq!(local.exit, ci.exit, "{} / {}", local.said, ci.said);
    assert_eq!(local.status, "advisory", "{}", local.said);
    assert_eq!(ci.status, "advisory", "{}", ci.said);
    assert_eq!(
        local.decisions, ci.decisions,
        "{} / {}",
        local.said, ci.said
    );
    Ok(())
}

/// `ripr check` reads the checked-out HEAD, so another `--head` cannot be
/// judged and is not a pass.
#[test]
fn a_head_other_than_the_checkout_is_refused_with_the_next_step() -> Result<(), String> {
    let repo = repo(
        "other-head",
        None,
        &[(
            "src/lib.rs",
            "pub fn over(a: i32) -> bool {\n    a >= 10\n}\n",
        )],
    )?;
    let output = ripr(
        &repo.0,
        &[
            "gate",
            "check",
            "--base",
            "origin/main",
            "--head",
            "origin/main",
        ],
    )?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains("check out origin/main and rerun without --head"),
        "{stderr}"
    );
    Ok(())
}

/// The files the producer writes beside the guidance document must not be a
/// report path the gate then overwrites.
#[test]
fn a_report_path_that_names_a_producer_file_is_refused() -> Result<(), String> {
    let repo = repo(
        "overlap",
        None,
        &[(
            "src/lib.rs",
            "pub fn over(a: i32) -> bool {\n    a >= 10\n}\n",
        )],
    )?;
    let output = ripr(
        &repo.0,
        &[
            "gate",
            "check",
            "--base",
            "origin/main",
            "--out",
            "target/ripr/review/comments.check.json",
        ],
    )?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("name the same file"), "{stderr}");
    Ok(())
}

/// The side files are overwritten, so a gate input or a file ripr did not
/// write is refused and left as it was.
#[test]
fn a_side_file_that_would_overwrite_a_file_is_refused() -> Result<(), String> {
    let repo = repo("side-files", None, &[("src/lib.rs", GAP)])?;
    for (flag, side) in [
        ("--labels-json", "out/g.check.json"),
        ("--baseline", "out/g.check.json"),
        ("--exception-policy", "out/g.gap-ledger.json"),
        ("--acknowledgements", "out/g.gap-ledger.md"),
        ("--suppression-policy", "out/g.check.json"),
        // Not an input, but not ripr's either.
        ("", "out/g.check.json"),
    ] {
        write(&repo.0, side, "{\"mine\": true}\n")?;
        let mut args = vec![
            "gate",
            "check",
            "--base",
            "origin/main",
            "--guidance-out",
            "out/g.json",
        ];
        if !flag.is_empty() {
            args.extend([flag, side]);
        }
        let output = ripr(&repo.0, &args)?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{flag}: {stderr}");
        assert!(stderr.contains("gate check"), "{flag}: {stderr}");
        assert!(stderr.contains(flag), "{flag}: {stderr}");
        let kept = std::fs::read_to_string(repo.0.join(side))
            .map_err(|err| format!("read {side}: {err}"))?;
        assert_eq!(kept, "{\"mine\": true}\n", "{flag}");
        std::fs::remove_file(repo.0.join(side)).map_err(|err| format!("remove: {err}"))?;
    }
    // A repeated flag: review-comments reads the last value, so that one is
    // the input to protect, an empty file included.
    write(&repo.0, "out/g.check.json", "")?;
    let output = ripr(
        &repo.0,
        &[
            "gate",
            "check",
            "--base",
            "origin/main",
            "--guidance-out",
            "out/g.json",
            "--suppression-policy",
            "other.toml",
            "--suppression-policy",
            "out/g.check.json",
        ],
    )?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("--suppression-policy names it"), "{stderr}");
    // Control: ripr's own side files are replaced on the next run, one a
    // stopped run left half written included.
    for _ in 0..2 {
        let output = ripr(
            &repo.0,
            &[
                "gate",
                "check",
                "--base",
                "origin/main",
                "--mode",
                "visible-only",
                "--guidance-out",
                "out/g.json",
            ],
        )?;
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        let check = repo.0.join("out/g.check.json");
        let written = std::fs::read_to_string(&check).map_err(|err| format!("read: {err}"))?;
        let half = written.chars().take(200).collect::<String>();
        std::fs::write(&check, half).map_err(|err| format!("truncate: {err}"))?;
    }
    Ok(())
}

/// An input that reaches a side file through a symlink is that side file.
#[cfg(unix)]
#[test]
fn an_input_linked_to_a_side_file_is_refused() -> Result<(), String> {
    let repo = repo("linked-input", None, &[("src/lib.rs", GAP)])?;
    let written = "{\"schema_version\":\"0.1\",\"tool\":\"ripr\"}\n";
    write(&repo.0, "out/g.check.json", written)?;
    std::os::unix::fs::symlink("out/g.check.json", repo.0.join("baseline.json"))
        .map_err(|err| format!("symlink: {err}"))?;
    let output = ripr(
        &repo.0,
        &[
            "gate",
            "check",
            "--base",
            "origin/main",
            "--guidance-out",
            "out/g.json",
            "--baseline",
            "baseline.json",
        ],
    )?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("--baseline names it"), "{stderr}");
    Ok(())
}

/// Control: another spelling of HEAD is HEAD.
#[test]
fn a_head_that_resolves_to_the_checkout_is_accepted() -> Result<(), String> {
    let repo = repo("same-head", None, &[("src/lib.rs", GAP)])?;
    let output = ripr(
        &repo.0,
        &[
            "gate",
            "check",
            "--base",
            "origin/main",
            "--head",
            "pr",
            "--mode",
            "visible-only",
        ],
    )?;
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    Ok(())
}
