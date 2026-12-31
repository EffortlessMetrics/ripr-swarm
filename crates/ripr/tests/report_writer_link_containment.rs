//! `receipt write` and `feedback record` write under `target/ripr/{receipts,
//! feedback}`, never the cache, so an explicit `RIPR_CACHE_DIR` must not waive
//! the escaping-link check, and `receipt write` must be guarded without
//! `--root` (#11477).
//!
//! A committed link must also not make `reports ci-summary` or `gate evaluate`
//! print a file from outside the project, or `init` create one there (#17514).

#![cfg(unix)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct Fixture {
    base: PathBuf,
    repo: PathBuf,
    victim: PathBuf,
    cache: PathBuf,
}

impl Fixture {
    fn new(label: &str, linked_child: &str) -> Result<Self, String> {
        let base = std::env::temp_dir().join(format!(
            "ripr-link-containment-{label}-{}-{}",
            std::process::id(),
            NEXT_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&base);
        let repo = base.join("repo");
        let victim = base.join("victim");
        let cache = base.join("cache");
        fs::create_dir_all(repo.join("target/ripr")).map_err(|e| e.to_string())?;
        fs::create_dir_all(&victim).map_err(|e| e.to_string())?;
        fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
        // Without `--root`, the command resolves the workspace root by walking
        // up from the current directory, as `ripr check` does (#17768). Make
        // the fixture its own workspace so that walk stops here and never
        // reaches an enclosing checkout (TMPDIR may sit inside one).
        fs::write(repo.join("Cargo.toml"), "[workspace]\nmembers = []\n")
            .map_err(|e| e.to_string())?;
        std::os::unix::fs::symlink(&victim, repo.join("target/ripr").join(linked_child))
            .map_err(|e| e.to_string())?;
        Ok(Self {
            base,
            repo,
            victim,
            cache,
        })
    }

    fn run(&self, args: &[&str]) -> Result<std::process::Output, String> {
        let cache = [("RIPR_CACHE_DIR", self.cache.as_path())];
        spawn(env!("CARGO_BIN_EXE_ripr"), args, &self.repo, &cache)
    }

    fn assert_refused_and_untouched(&self, output: &std::process::Output) -> Result<(), String> {
        let stderr = String::from_utf8_lossy(&output.stderr);
        if output.status.success() || !stderr.contains("resolves outside the workspace") {
            return Err(format!(
                "expected escaping-link refusal, got {:?}: {stderr}",
                output.status
            ));
        }
        let leaked = count_files(&self.victim);
        if leaked != 0 {
            return Err(format!("{leaked} file(s) written through the link"));
        }
        Ok(())
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

/// The one spawn in this file, with the workflow environment `ci-summary`
/// reads removed so the run under test is the same on a CI host.
fn spawn(
    program: &str,
    args: &[&str],
    cwd: &Path,
    envs: &[(&str, &Path)],
) -> Result<std::process::Output, String> {
    let mut command = Command::new(program);
    command.args(args).current_dir(cwd);
    for name in [
        "GITHUB_EVENT_NAME",
        "RIPR_COMMENT_MODE",
        "RIPR_GATE_BASELINE",
        "RIPR_GATE_MODE",
        "RIPR_UPLOAD_SARIF",
    ] {
        command.env_remove(name);
    }
    for (name, value) in envs {
        command.env(name, value);
    }
    command
        .output()
        .map_err(|e| format!("run {program} {args:?}: {e}"))
}

/// Text that exists only in files outside the project.
const OUTSIDE_MARKER: &str = "OUTSIDE_FILE_MARKER_17514";

/// A project directory beside an `outside` directory it must not reach.
struct Project {
    base: PathBuf,
    repo: PathBuf,
    outside: PathBuf,
}

impl Project {
    fn new(label: &str) -> Result<Self, String> {
        let base = std::env::temp_dir().join(format!(
            "ripr-linked-input-{label}-{}-{}",
            std::process::id(),
            NEXT_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&base);
        let project = Self {
            repo: base.join("repo"),
            outside: base.join("outside"),
            base,
        };
        fs::create_dir_all(&project.repo).map_err(|e| e.to_string())?;
        fs::create_dir_all(&project.outside).map_err(|e| e.to_string())?;
        Ok(project)
    }

    fn write(path: &Path, text: &str) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        fs::write(path, text).map_err(|e| e.to_string())
    }

    fn link(&self, target: &Path, name: &str) -> Result<(), String> {
        let link = self.repo.join(name);
        if let Some(parent) = link.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::os::unix::fs::symlink(target, link).map_err(|e| e.to_string())
    }

    /// Exit status, and stdout followed by stderr.
    fn ripr(&self, args: &[&str]) -> Result<(Option<i32>, String), String> {
        self.ripr_with(args, &[])
    }

    fn ripr_with(
        &self,
        args: &[&str],
        envs: &[(&str, &Path)],
    ) -> Result<(Option<i32>, String), String> {
        let output = spawn(env!("CARGO_BIN_EXE_ripr"), args, &self.repo, envs)?;
        let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&output.stderr));
        Ok((output.status.code(), text))
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn ensure_that(condition: bool, what: &str, text: &str) -> Result<(), String> {
    if condition {
        Ok(())
    } else {
        Err(format!("{what}:\n{text}"))
    }
}

const CI_SUMMARY: &[&str] = &[
    "reports",
    "ci-summary",
    "--root",
    ".",
    "--full",
    "--comment-mode",
    "plan",
];
const PLAN_JSON: &str = "target/ripr/review/comment-publish-plan.json";
const PLAN_MD: &str = "target/ripr/review/comment-publish-plan.md";

#[test]
fn ci_summary_prints_a_regular_publish_plan() -> Result<(), String> {
    let project = Project::new("summary-regular")?;
    Project::write(&project.repo.join(PLAN_JSON), r#"{"status":"ready"}"#)?;
    Project::write(&project.repo.join(PLAN_MD), "PLAN_BODY_LINE\n")?;

    let (code, text) = project.ripr(CI_SUMMARY)?;

    ensure_that(code == Some(0), "exit", &text)?;
    ensure_that(text.contains("PLAN_BODY_LINE"), "plan not inline", &text)?;
    ensure_that(!text.contains("Report files not read"), "refusal", &text)
}

#[test]
fn ci_summary_does_not_print_a_report_linked_from_outside() -> Result<(), String> {
    let project = Project::new("summary-leaf")?;
    Project::write(&project.repo.join(PLAN_JSON), r#"{"status":"ready"}"#)?;
    let secret = project.outside.join("secret.txt");
    Project::write(&secret, OUTSIDE_MARKER)?;
    project.link(&secret, PLAN_MD)?;

    let (code, text) = project.ripr(CI_SUMMARY)?;

    ensure_that(code == Some(0), "exit", &text)?;
    ensure_that(!text.contains(OUTSIDE_MARKER), "outside content", &text)?;
    ensure_that(
        text.contains("- `target/ripr/review/comment-publish-plan.md`: it is a link"),
        "refusal does not name the file",
        &text,
    )
}

#[test]
fn ci_summary_does_not_show_fields_of_a_json_report_linked_from_outside() -> Result<(), String> {
    let project = Project::new("summary-json")?;
    let start = format!(
        r#"{{"status":"blocked","selected":{{"message":"{OUTSIDE_MARKER}","static_limit_kind":"{OUTSIDE_MARKER}"}}}}"#
    );
    let outside = project.outside.join("start-here.json");
    Project::write(&outside, &start)?;
    project.link(&outside, "target/ripr/reports/start-here.json")?;

    for args in [CI_SUMMARY, &["reports", "ci-summary", "--root", "."]] {
        let (code, text) = project.ripr(args)?;

        ensure_that(code == Some(0), "exit", &text)?;
        ensure_that(!text.contains(OUTSIDE_MARKER), "outside content", &text)?;
        ensure_that(
            text.contains("- `target/ripr/reports/start-here.json`: it is a link"),
            "refusal does not name the file",
            &text,
        )?;
    }
    Ok(())
}

const PR_GUIDANCE: &str = r#"{
  "schema_version": "0.1",
  "tool": "ripr",
  "status": "advisory",
  "comments": [],
  "summary_only": [],
  "suppressed": []
}"#;
const EMPTY_POLICY: &str = "schema_version = 1\npolicy = \"quality-gate-exceptions\"\n";

/// Run the gate with one ledger flag, then return everything it printed or
/// wrote.
fn gate(project: &Project, flag: &str, ledger: &str) -> Result<String, String> {
    Project::write(&project.repo.join("guidance.json"), PR_GUIDANCE)?;
    let (_, mut text) = project.ripr(&[
        "gate",
        "evaluate",
        "--root",
        ".",
        "--pr-guidance",
        "guidance.json",
        flag,
        ledger,
    ])?;
    for name in ["gate-decision.json", "gate-decision.md"] {
        let path = project.repo.join("target/ripr/reports").join(name);
        let written = fs::read_to_string(&path).map_err(|e| format!("{name}: {e}\n{text}"))?;
        text.push_str(&written);
    }
    Ok(text)
}

#[test]
fn gate_accepts_a_regular_exception_policy() -> Result<(), String> {
    let project = Project::new("gate-regular")?;
    Project::write(&project.repo.join("policy.toml"), EMPTY_POLICY)?;

    let text = gate(&project, "--exception-policy", "policy.toml")?;

    ensure_that(
        text.contains(r#""ledger_status": "active""#) && text.contains(r#""config_errors": []"#),
        "regular ledger not loaded",
        &text,
    )
}

#[test]
fn gate_does_not_read_a_ledger_linked_from_outside() -> Result<(), String> {
    for (flag, ledger) in [
        ("--exception-policy", "policy.toml"),
        ("--acknowledgements", "policy.toml"),
        // A `..` that stays inside the root is no exemption.
        ("--exception-policy", "sub/../policy.toml"),
        ("--acknowledgements", "./sub/../policy.toml"),
    ] {
        let project = Project::new("gate-link")?;
        fs::create_dir_all(project.repo.join("sub")).map_err(|e| e.to_string())?;
        let secret = project.outside.join("secret.txt");
        Project::write(&secret, OUTSIDE_MARKER)?;
        project.link(&secret, "policy.toml")?;

        let text = gate(&project, flag, ledger)?;

        ensure_that(!text.contains(OUTSIDE_MARKER), "outside content", &text)?;
        ensure_that(
            text.contains("policy.toml` resolves outside the repository root, so it was not read"),
            "refusal does not name the file",
            &text,
        )?;
    }
    Ok(())
}

/// A guidance document with one candidate, whose identity fields are `tag`.
fn guidance_with_candidate(tag: &str) -> String {
    format!(
        r#"{{"schema_version":"0.1","tool":"ripr","status":"advisory","comments":[{{"id":"{tag}","seam_id":"{tag}","canonical_gap_id":"{tag}","class":"weakly_exposed","severity":"warning","confidence":"high","placement":{{"path":"{tag}.rs","line":1,"side":"RIGHT"}}}}],"summary_only":[],"suppressed":[]}}"#
    )
}

/// Run `gate evaluate` over `guidance.json` with any extra flags, then return
/// everything it printed or wrote.
fn gate_on_guidance(project: &Project, extra: &[&str]) -> Result<String, String> {
    let mut args = vec![
        "gate",
        "evaluate",
        "--root",
        ".",
        "--pr-guidance",
        "guidance.json",
    ];
    args.extend(extra);
    let (_, mut text) = project.ripr(&args)?;
    for name in ["gate-decision.json", "gate-decision.md"] {
        let path = project.repo.join("target/ripr/reports").join(name);
        let written = fs::read_to_string(&path).map_err(|e| format!("{name}: {e}\n{text}"))?;
        text.push_str(&written);
    }
    Ok(text)
}

#[test]
fn gate_reads_regular_guidance() -> Result<(), String> {
    let project = Project::new("guidance-regular")?;
    Project::write(
        &project.repo.join("guidance.json"),
        &guidance_with_candidate("INSIDE_CANDIDATE"),
    )?;

    let text = gate_on_guidance(&project, &[])?;

    ensure_that(
        text.contains("INSIDE_CANDIDATE"),
        "candidate missing",
        &text,
    )
}

#[test]
fn gate_does_not_read_guidance_or_other_inputs_linked_from_outside() -> Result<(), String> {
    let project = Project::new("guidance-link")?;
    let outside = project.outside.join("guid.json");
    Project::write(&outside, &guidance_with_candidate(OUTSIDE_MARKER))?;
    project.link(&outside, "guidance.json")?;
    // Guidance alone first: a gap ledger would supply the candidates instead.
    let alone = gate_on_guidance(&project, &[])?;
    ensure_that(!alone.contains(OUTSIDE_MARKER), "outside content", &alone)?;
    let flags = [
        "--gap-ledger",
        "--baseline",
        "--labels-json",
        "--recommendation-calibration",
        "--mutation-calibration",
        "--repo-exposure",
        "--sarif-policy",
    ];
    for flag in flags {
        project.link(&outside, &format!("{}.json", &flag[2..]))?;
    }
    let files: Vec<String> = flags.iter().map(|f| format!("{}.json", &f[2..])).collect();
    let mut extra = Vec::new();
    for (flag, file) in flags.iter().zip(&files) {
        extra.extend([*flag, file.as_str()]);
    }

    let text = gate_on_guidance(&project, &extra)?;

    ensure_that(!text.contains(OUTSIDE_MARKER), "outside content", &text)?;
    for file in files.iter().map(String::as_str).chain(["guidance.json"]) {
        ensure_that(
            text.contains(&format!(
                "{file} failed: it resolves outside the repository root"
            )) || text.contains(&format!(
                "{file} is invalid: read failed: it resolves outside the repository root"
            )),
            file,
            &text,
        )?;
    }
    ensure_that(
        !text.contains(r#""content_hash": "sha256:"#),
        "an outside file was hashed",
        &text,
    )
}

/// The canonical delta at its default path has two readers in a gate run.
/// A malformed outside file shows whether either one opened it: a parse
/// complaint can only come from a reader that did.
#[test]
fn gate_reads_a_refused_canonical_delta_with_neither_reader() -> Result<(), String> {
    let project = Project::new("delta-link")?;
    Project::write(
        &project.repo.join("guidance.json"),
        &guidance_with_candidate("INSIDE_CANDIDATE"),
    )?;
    let outside = project.outside.join("delta.json");
    Project::write(&outside, "{")?;
    project.link(&outside, "target/ripr/pr/canonical-delta.json")?;

    let text = gate_on_guidance(&project, &[])?;

    ensure_that(
        text.contains("read canonical delta failed: it resolves outside the repository root"),
        "the refusal is missing",
        &text,
    )?;
    ensure_that(
        !text.contains("parse canonical delta failed"),
        "a reader opened the outside file",
        &text,
    )
}

#[test]
fn ci_summary_neither_reads_nor_lists_a_report_directory_outside() -> Result<(), String> {
    let project = Project::new("summary-directory")?;
    let review = project.outside.join("review");
    let reports = project.outside.join("reports");
    Project::write(
        &review.join("comment-publish-plan.json"),
        &format!(r#"{{"status":"{OUTSIDE_MARKER}"}}"#),
    )?;
    Project::write(
        &reports.join(format!("preview-promotion-{OUTSIDE_MARKER}-x.json")),
        "{}",
    )?;
    Project::write(
        &reports.join(format!("preview-promotion-{OUTSIDE_MARKER}-x.md")),
        "x\n",
    )?;
    project.link(&review, "target/ripr/review")?;
    project.link(&reports, "target/ripr/reports")?;
    // With the cache moved, the write guard does not stop the run first.
    let cache = project.base.join("cache");

    let (code, text) = project.ripr_with(CI_SUMMARY, &[("RIPR_CACHE_DIR", &cache)])?;

    ensure_that(code == Some(0), "exit", &text)?;
    ensure_that(
        !text.contains(OUTSIDE_MARKER),
        "outside name or content",
        &text,
    )?;
    for name in ["target/ripr/reports", "target/ripr/review"] {
        ensure_that(
            text.contains(&format!(
                "- `{name}`: its report directory resolves outside the project"
            )),
            name,
            &text,
        )?;
    }
    ensure_that(
        text.contains("PR test guidance report: not generated yet"),
        "outside directory counted as present",
        &text,
    )
}

#[test]
fn pr_comments_summary_says_a_linked_gate_decision_was_not_read() -> Result<(), String> {
    const DECISION: &str = "target/ripr/reports/gate-decision.json";
    let blocked = r#"{"mode":"acknowledgeable","status":"blocked","decisions":[]}"#;
    let args = [
        "pr-comments",
        "summary",
        "--root",
        ".",
        "--pull-request",
        "1",
        "--head-sha",
        "abc123",
        "--pr-guidance",
        "guidance.json",
    ];
    let mode = [("RIPR_GATE_MODE", Path::new("acknowledgeable"))];
    for linked in [false, true] {
        let project = Project::new("comments-gate")?;
        Project::write(&project.repo.join("guidance.json"), PR_GUIDANCE)?;
        if linked {
            let outside = project.outside.join("decision.json");
            Project::write(&outside, blocked)?;
            project.link(&outside, DECISION)?;
        } else {
            Project::write(&project.repo.join(DECISION), blocked)?;
        }

        let (code, text) = project.ripr_with(&args, &mode)?;

        ensure_that(code == Some(0), "exit", &text)?;
        ensure_that(
            text.contains(&format!("did not read `{DECISION}`: it is a link")) == linked,
            "warning",
            &text,
        )?;
    }
    Ok(())
}

/// The plan's text is posted on the pull request, so guidance that a link
/// takes outside the project is not planned from. The same guidance inside the
/// project is, also when the command runs in a subdirectory and the link stays
/// in the project.
#[test]
fn pr_comments_plan_does_not_read_guidance_linked_from_outside() -> Result<(), String> {
    let guidance = format!(
        r#"{{"comments":[{{"id":"a","dedupe_key":"ripr:a","gap_state":"actionable","placement":{{"path":"src/lib.rs","line":7,"side":"RIGHT","mode":"exact_seam_line"}},"reason":"{OUTSIDE_MARKER}"}}],"summary_only":[],"suppressed":[]}}"#
    );
    let args = [
        "pr-comments",
        "plan",
        "--root",
        ".",
        "--pr-guidance",
        "linked.json",
        "--mode",
        "plan",
    ];
    for inside in [true, false] {
        let project = Project::new("comments-plan")?;
        let home = if inside {
            &project.repo
        } else {
            &project.outside
        };
        let file = home.join("data/guidance.json");
        Project::write(&file, &guidance)?;
        project.link(&file, "linked.json")?;
        project.link(&file, "sub/linked.json")?;

        let (_, text) = project.ripr(&args)?;
        let plan = fs::read_to_string(project.repo.join(PLAN_JSON)).unwrap_or_default();
        ensure_that(plan.contains(OUTSIDE_MARKER) == inside, "plan", &plan)?;
        ensure_that(
            format!("{text}{plan}").contains("resolves outside the repository root") != inside,
            "refusal",
            &format!("{text}{plan}"),
        )?;

        let mut from_subdirectory = args.to_vec();
        from_subdirectory[3] = "..";
        let output = spawn(
            env!("CARGO_BIN_EXE_ripr"),
            &from_subdirectory,
            &project.repo.join("sub"),
            &[],
        )?;
        let plan = fs::read_to_string(project.repo.join(PLAN_JSON)).unwrap_or_default();
        ensure_that(
            plan.contains(OUTSIDE_MARKER) == inside,
            "plan from a subdirectory",
            &format!("{plan}{}", String::from_utf8_lossy(&output.stderr)),
        )?;
    }
    Ok(())
}

#[test]
fn gate_reports_a_ledger_parse_error_without_the_source_line() -> Result<(), String> {
    for flag in ["--exception-policy", "--acknowledgements"] {
        let project = Project::new("gate-excerpt")?;
        // An absolute path is the caller's own choice and is still read.
        let outside = project.outside.join("environ");
        Project::write(&outside, &format!("{OUTSIDE_MARKER}\0\n"))?;

        let text = gate(&project, flag, &outside.display().to_string())?;

        ensure_that(!text.contains(OUTSIDE_MARKER), "source line", &text)?;
        ensure_that(
            text.contains("is not valid TOML: ") && text.contains("(line 1, column "),
            "parse error lost its location",
            &text,
        )?;
    }
    Ok(())
}

/// `init --ci` analyzes the checkout root, so the project is its own one and
/// an enclosing checkout around the temp directory is never consulted.
fn init_project(label: &str) -> Result<Project, String> {
    let project = Project::new(label)?;
    let output = spawn("git", &["init", "--quiet"], &project.repo, &[])?;
    ensure_that(
        output.status.success(),
        "git init",
        &String::from_utf8_lossy(&output.stderr),
    )?;
    Ok(project)
}

#[test]
fn init_does_not_create_files_through_a_link_that_leaves_the_project() -> Result<(), String> {
    for (link, args) in [
        (".github", &["init", "--ci", "github"][..]),
        (".github/workflows", &["init", "--ci", "github"]),
        (".github", &["init", "--ci", "github", "--dry-run"]),
        (".cursor", &["init", "--agents", "all"]),
        (".cursor", &["init", "--agents", "cursor", "--mcp"]),
    ] {
        let project = init_project("init-escape")?;
        project.link(&project.outside, link)?;

        let (code, text) = project.ripr(args)?;

        ensure_that(code == Some(2), "exit", &text)?;
        ensure_that(
            text.contains("resolves outside the workspace")
                && text.contains("replace it with a real directory")
                && text.contains(link),
            "refusal",
            &text,
        )?;
        ensure_that(count_files(&project.outside) == 0, "written outside", &text)?;
        for name in ["ripr.toml", "CLAUDE.md", "AGENTS.md", ".mcp.json"] {
            ensure_that(!project.repo.join(name).exists(), "partial init", &text)?;
        }
    }
    Ok(())
}

#[test]
fn init_follows_a_directory_link_that_stays_inside_the_project() -> Result<(), String> {
    let project = init_project("init-inside")?;
    let shared = project.repo.join("shared");
    fs::create_dir_all(&shared).map_err(|e| e.to_string())?;
    project.link(&shared, ".github")?;

    let (code, text) = project.ripr(&["init", "--ci", "github"])?;

    ensure_that(code == Some(0), "exit", &text)?;
    ensure_that(
        shared.join("workflows/ripr.yml").is_file(),
        "missing",
        &text,
    )
}

fn count_files(dir: &Path) -> usize {
    fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| {
                    let path = entry.path();
                    if path.is_dir() { count_files(&path) } else { 1 }
                })
                .sum()
        })
        .unwrap_or(0)
}

#[test]
fn receipt_write_refuses_escaping_receipts_link_even_with_cache_dir_set() -> Result<(), String> {
    let fixture = Fixture::new("receipt", "receipts")?;
    let output = fixture.run(&[
        "receipt",
        "write",
        "--gap",
        "g",
        "--verify-command",
        "c",
        "--status",
        "passed",
    ])?;
    fixture.assert_refused_and_untouched(&output)
}

#[test]
fn feedback_record_refuses_escaping_feedback_link_even_with_cache_dir_set() -> Result<(), String> {
    let fixture = Fixture::new("feedback", "feedback")?;
    let output = fixture.run(&[
        "feedback",
        "record",
        "--snapshot",
        "snap",
        "--reason",
        "useful_actionable",
        "--root",
        ".",
    ])?;
    fixture.assert_refused_and_untouched(&output)
}
