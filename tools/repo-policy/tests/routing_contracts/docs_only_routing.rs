//! Execute the production Actions shell against real Git DAGs, not a copied classifier.
//! The workflow runs on Ubuntu; these subprocess fixtures require Bash and Git on Unix.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

const WORKFLOW: &str = include_str!("../../../../.github/workflows/routed-rust.yml");
type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

static NEXT_FIXTURE: AtomicU64 = AtomicU64::new(0);

fn job(name: &str) -> TestResult<&str> {
    let marker = format!("\n  {name}:\n");
    let (_, tail) = WORKFLOW
        .split_once(&marker)
        .ok_or("production job exists")?;
    let end = tail
        .match_indices('\n')
        .find_map(|(offset, _)| {
            let next = &tail[offset + 1..];
            (next.starts_with("  ") && !next.starts_with("   ") && !next.starts_with("  #"))
                .then_some(offset)
        })
        .unwrap_or(tail.len());
    Ok(&tail[..end])
}

fn result_step() -> TestResult<&'static str> {
    let (_, step) = job("result")?
        .split_once("      - name: Summarize routed result\n")
        .ok_or("production summary step exists")?;
    Ok(step)
}

fn detector_step() -> TestResult<&'static str> {
    let detector = job("detect-docs-only")?;
    let marker = "      - name: Check whether every changed file is docs/spec/markdown\n";
    assert_eq!(detector.matches(marker).count(), 1);
    let (_, tail) = detector.split_once(marker).ok_or("classification step")?;
    tail.split("\n      - ")
        .next()
        .ok_or_else(|| "classification step body".into())
}

fn extension_step(name: &str) -> TestResult<&'static str> {
    let marker = format!("      - name: {name}\n");
    let selection = job("vscode-select")?;
    assert_eq!(selection.matches(marker.as_str()).count(), 1);
    let (_, tail) = selection
        .split_once(marker.as_str())
        .ok_or("extension selection step")?;
    tail.split("\n      - ")
        .next()
        .ok_or_else(|| "extension selection step body".into())
}

fn shell(name: &str) -> TestResult<String> {
    let source = if name == "result" {
        result_step()?
    } else if name == "detect-docs-only" {
        detector_step()?
    } else if name == "vscode-select" {
        extension_step("Detect extension surface change")?
    } else {
        job(name)?
    };
    step_shell(source)
}

fn step_shell(source: &str) -> TestResult<String> {
    assert_eq!(source.matches("        run: |\n").count(), 1);
    let (_, body) = source.split_once("        run: |\n").ok_or("shell block")?;
    let script = body
        .lines()
        .take_while(|line| line.is_empty() || line.starts_with("          "))
        .map(|line| line.strip_prefix("          ").unwrap_or(line))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !script.trim().is_empty(),
        "production script must be nonempty"
    );
    Ok(script)
}

fn vscode_step_shell() -> TestResult<String> {
    let (_, tail) = job("result")?
        .split_once("      - name: Require the extension e2e result for the admitted head\n")
        .ok_or("production extension e2e step exists")?;
    let (step, _) = tail
        .split_once("      - name: Summarize routed result\n")
        .ok_or("summary step follows the extension e2e step")?;
    let (_, body) = step.split_once("        run: |\n").ok_or("shell block")?;
    Ok(body
        .lines()
        .take_while(|line| line.is_empty() || line.starts_with("          "))
        .map(|line| line.strip_prefix("          ").unwrap_or(line))
        .collect::<Vec<_>>()
        .join("\n"))
}

fn capability_shell() -> TestResult<String> {
    docs_scope_shell("Capability registry checks (SUPPORT_TIERS.md, preview guide or spec change)")
}

fn docs_scope_shell(name: &str) -> TestResult<String> {
    let source = job("docs-gate")?;
    let marker = format!("      - name: {name}\n");
    assert_eq!(source.matches(marker.as_str()).count(), 1);
    let (_, tail) = source
        .split_once(marker.as_str())
        .ok_or("docs scope step")?;
    let step = tail.split("\n      - ").next().ok_or("step body")?;
    for binding in [
        "          RIPR_DOCS_QUALIFICATION_SCOPE: target/ripr/reports/docs-qualification-scope.nul",
        "          RIPR_DOCS_PROTECTED_MAIN: ${{ steps.docs-scope.outputs.protected_main }}",
        "          RIPR_DOCS_EVENT_BASE: ${{ steps.docs-scope.outputs.base }}",
        "          RIPR_DOCS_EVENT_HEAD: ${{ steps.docs-scope.outputs.head }}",
    ] {
        assert_eq!(step.lines().filter(|line| *line == binding).count(), 1);
    }
    let (_, body) = step.split_once("        run: |\n").ok_or("step shell")?;
    let script = body
        .lines()
        .take_while(|line| line.is_empty() || line.starts_with("          "))
        .map(|line| line.strip_prefix("          ").unwrap_or(line))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(!script.trim().is_empty());
    Ok(script)
}

const CAPABILITY_CALLS: &str = "xtask capability-docs --check\nxtask check-capability-producers\n";

const MARKDOWN_CALLS: &str = "test -p ripr --test cli_reference_doc --test troubleshooting_guide --test user_journeys --test documented_commands --test generated_review_workflow\ntest -p repo-policy --test future_clippy\n";

#[test]
fn markdown_selector_keeps_provisional_contract_paths() -> TestResult {
    let fixture = Fixture::new()?;
    let protected = fixture.git(&["rev-parse", "HEAD"])?;
    fixture.write("docs/CLI_REFERENCE.md", "Provisional command contract\n")?;
    let base = fixture.commit()?;
    fixture.write("changelog.d/tip.md", "Documentation tip\n")?;
    let head = fixture.commit()?;
    let script = docs_scope_shell("Markdown contract tests (ripr and repo-policy asserted docs)")?;
    let (output, calls) =
        capability_calls_for_cohort(&fixture, &script, &protected, &base, &head, "0")?;
    assert!(output.status.success(), "{output:?}");
    assert_eq!(calls, MARKDOWN_CALLS);
    let (output, calls) =
        capability_calls_for_cohort(&fixture, &script, &protected, &base, &head, "37")?;
    assert_eq!(output.status.code(), Some(37));
    assert_eq!(calls.lines().count(), 1, "native failure is not swallowed");
    let producer = "cargo policy qualification-scope paths";
    assert_eq!(script.matches(producer).count(), 1);
    let mutant = script.replace(
        producer,
        "git diff --no-renames --name-only -z \"$BASE_SHA\" \"$HEAD_SHA\"",
    );
    assert_ne!(mutant, script);
    let (output, calls) =
        capability_calls_for_cohort(&fixture, &mutant, &protected, &base, &head, "0")?;
    assert!(output.status.success(), "{output:?}");
    assert!(
        calls.is_empty(),
        "tip-only selection loses the prefix contract"
    );
    Ok(())
}

#[test]
fn workflow_settings_change_requires_a_nonempty_libtest_receipt() -> TestResult {
    let fixture = Fixture::new()?;
    let protected = fixture.git(&["rev-parse", "HEAD"])?;
    fixture.write("README.md", "Earlier sort key\n")?;
    fixture.write("docs/CI.md", "Workflow settings\n")?;
    let base = fixture.commit()?;
    fixture.write("docs/how-to/triage-a-finding.md", "Prose tip\n")?;
    let head = fixture.commit()?;
    let script = docs_scope_shell("Markdown contract tests (ripr and repo-policy asserted docs)")?;
    let names = [
        "cli::commands::tests::generated_workflow_env_comments_match_the_gate_contract",
        "cli::commands::tests::ci_doc_describes_only_what_the_generated_workflow_has",
    ];
    // Only the libtest build is narrowed (#20606). The witness prefixes every
    // call that sees the setting, so a leak changes the other two lines.
    let expected = format!(
        "{MARKDOWN_CALLS}RIPR_LIB_TEST_AREAS=cli test --locked -p ripr --lib -- {} --exact --format=pretty --color=never\n",
        names.join(" ")
    );
    let line = |name: &str| format!("test {name} ... ok");
    // Either contract alone, or a zero-case run, is refused by name.
    for (receipt, missing) in [
        (String::new(), names[0]),
        (line(names[0]), names[1]),
        (line(names[1]), names[0]),
        (
            format!("{}\ntest {} ... FAILED", line(names[0]), names[1]),
            names[1],
        ),
    ] {
        let (refused, calls) = capability_calls_with_receipt(
            &fixture, &script, &protected, &base, &head, "0", &receipt,
        )?;
        assert_eq!(refused.status.code(), Some(1), "{receipt:?}: {refused:?}");
        assert_eq!(calls, expected);
        assert!(
            String::from_utf8(refused.stdout)?.contains(&format!(
                "missing exact CI settings contract result: {missing}"
            )),
            "{receipt:?}"
        );
    }

    let receipt = names.map(line).join("\n");
    let (passed, calls) =
        capability_calls_with_receipt(&fixture, &script, &protected, &base, &head, "0", &receipt)?;
    assert!(passed.status.success(), "{passed:?}");
    assert_eq!(calls, expected);
    let (failed, calls) = capability_calls_with_receipt(
        &fixture, &script, &protected, &base, &head, "lib:37", &receipt,
    )?;
    assert_eq!(
        failed.status.code(),
        Some(37),
        "passing lines cannot override cargo failure"
    );
    assert_eq!(calls, expected);

    // No other step, job or `GITHUB_ENV` write may narrow a later build.
    let settings = WORKFLOW
        .lines()
        .map(str::trim_start)
        .filter(|line| !line.starts_with('#') && line.contains("RIPR_LIB_TEST_AREAS"))
        .collect::<Vec<_>>();
    assert_eq!(settings.len(), 1, "{settings:?}");
    assert!(settings[0].starts_with("RIPR_LIB_TEST_AREAS=cli cargo test --locked -p ripr --lib "));

    // Once the prefix is landed, the same prose tip has no new settings obligation.
    let (prose, calls) = capability_calls(&fixture, &script, &base, &head, "0")?;
    assert!(prose.status.success(), "{prose:?}");
    assert!(calls.is_empty());
    Ok(())
}

fn capability_calls(
    fixture: &Fixture,
    script: &str,
    base: &str,
    head: &str,
    cargo_exit: &str,
) -> TestResult<(Output, String)> {
    capability_calls_for_cohort(fixture, script, base, base, head, cargo_exit)
}

fn capability_calls_for_cohort(
    fixture: &Fixture,
    script: &str,
    protected_main: &str,
    base: &str,
    head: &str,
    cargo_exit: &str,
) -> TestResult<(Output, String)> {
    capability_calls_with_receipt(fixture, script, protected_main, base, head, cargo_exit, "")
}

fn capability_calls_with_receipt(
    fixture: &Fixture,
    script: &str,
    protected_main: &str,
    base: &str,
    head: &str,
    cargo_exit: &str,
    receipt: &str,
) -> TestResult<(Output, String)> {
    let calls = fixture.root.join(".git/capability-calls");
    fs::write(&calls, "")?;
    let temporary = fixture.root.join(".git/selector-temp");
    fs::create_dir_all(&temporary)?;
    // Execute the actual scope authority against this Git graph. Only its
    // Cargo transport and the product commands are witnesses below. A
    // `lib:<code>` exit fails only the libtest command.
    let inventory = fixture.root.join(".git/docs-qualification-scope.nul");
    let scope =
        repo_policy::qualification_scope::capture(&fixture.root, protected_main, base, head)
            .and_then(|scope| {
                fs::write(&inventory, scope.bytes()).map_err(|error| error.to_string())?;
                repo_policy::qualification_scope::load(
                    &fixture.root,
                    &inventory,
                    protected_main,
                    base,
                    head,
                )
            });
    let mut bytes = Vec::new();
    let scope_exit = match scope {
        Ok(scope) => {
            for path in scope.paths() {
                bytes.extend_from_slice(path.as_bytes());
                bytes.push(0);
            }
            "0"
        }
        Err(_) => "1",
    };
    fs::write(fixture.root.join(".git/scope-paths"), bytes)?;
    let script = format!(
        "cargo() {{ if [ \"$*\" = 'policy qualification-scope paths' ]; then cat .git/scope-paths; return \"$SCOPE_EXIT\"; fi; printf '%s\\n' \"${{RIPR_LIB_TEST_AREAS+RIPR_LIB_TEST_AREAS=$RIPR_LIB_TEST_AREAS }}$*\" >> .git/capability-calls; if [ -n \"$TEST_RECEIPT\" ]; then printf '%s\\n' \"$TEST_RECEIPT\"; fi; case \"$CARGO_EXIT\" in lib:*) case \"$*\" in *' --lib '*) return \"${{CARGO_EXIT#lib:}}\" ;; esac; return 0 ;; esac; return \"$CARGO_EXIT\"; }}\n{script}"
    );
    let output = fixture.run(
        &script,
        &[
            ("BASE_SHA", base),
            ("HEAD_SHA", head),
            ("CARGO_EXIT", cargo_exit),
            ("TEST_RECEIPT", receipt),
            ("SCOPE_EXIT", scope_exit),
            ("TMPDIR", ".git/selector-temp"),
        ],
        None,
    )?;
    let calls = fs::read_to_string(calls)?;
    assert_eq!(fs::read_dir(temporary)?.count(), 0, "selector temp cleanup");
    Ok((output, calls))
}

#[test]
fn capability_selector_runs_both_checks_for_docs_only_add_edit_delete() -> TestResult {
    let script = capability_shell()?;
    let detector = shell("detect-docs-only")?;
    for path in [
        "docs/status/SUPPORT_TIERS.md",
        "docs/LANGUAGE_ADAPTER_PREVIEW.md",
        "docs/specs/RIPR-SPEC-9999-selector.md",
        "docs/specs/nested/café with spaces.md",
    ] {
        let fixture = Fixture::new()?;
        let mut base = fixture.git(&["rev-parse", "HEAD"])?;
        for content in [Some("added\n"), Some("edited\n"), None] {
            match content {
                Some(text) => fixture.write(path, text)?,
                None => fs::remove_file(fixture.root.join(path))?,
            }
            let head = fixture.commit()?;
            assert!(fixture.detect(&detector, "pull_request", &base, &head, None)?);
            let (output, calls) = capability_calls(&fixture, &script, &base, &head, "0")?;
            assert!(output.status.success(), "{path:?}: {output:?}");
            assert_eq!(calls, CAPABILITY_CALLS, "{path:?}, {content:?}");
            base = head;
        }
    }
    Ok(())
}

#[test]
fn capability_selector_rejects_unrelated_and_hostile_path_records() -> TestResult {
    let script = capability_shell()?;
    for path in [
        "README.md",
        "docs/other.md",
        "docs/status/SUPPORT_TIERS.md.bak",
        "docs/LANGUAGE_ADAPTER_PREVIEW.md.backup",
        "docs/specs-neighbor/ordinary.md",
        "other/docs/specs/ordinary.md",
        "docs/status/support_tiers.md",
        "other/café.md",
        "other/quote\".md",
        "other/tab\tname.md",
        "other/slash\\name.md",
        "other/line\ndocs/specs/forged.md",
    ] {
        let fixture = Fixture::new()?;
        let base = fixture.git(&["rev-parse", "HEAD"])?;
        fixture.write(path, "unrelated\n")?;
        let head = fixture.commit()?;
        let (output, calls) = capability_calls(&fixture, &script, &base, &head, "0")?;
        assert!(output.status.success(), "{path:?}: {output:?}");
        assert!(calls.is_empty(), "unrelated {path:?} selected: {calls}");
    }
    Ok(())
}

#[test]
fn capability_selector_uses_nul_records_independent_of_quote_path() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.git(&["config", "core.quotePath", "true"])?;
    let base = fixture.git(&["rev-parse", "HEAD"])?;
    fixture.write("docs/specs/café.md", "unicode\n")?;
    let head = fixture.commit()?;
    let script = capability_shell()?;
    let (output, calls) = capability_calls(&fixture, &script, &base, &head, "0")?;
    assert!(output.status.success(), "{output:?}");
    assert_eq!(calls, CAPABILITY_CALLS);
    fixture.git(&["config", "core.quotePath", "false"])?;
    let (output, calls) = capability_calls(&fixture, &script, &base, &head, "0")?;
    assert!(output.status.success(), "{output:?}");
    assert_eq!(calls, CAPABILITY_CALLS, "NUL output ignores quotePath");
    let producer = "cargo policy qualification-scope paths";
    assert_eq!(script.matches(producer).count(), 1);
    let mutant = script.replace(
        producer,
        "cargo policy qualification-scope paths | tr '\\0' '\\n'",
    );
    assert_ne!(
        mutant, script,
        "the NUL-loss mutation must change production"
    );
    let (output, calls) = capability_calls(&fixture, &mutant, &base, &head, "0")?;
    assert!(output.status.success(), "{output:?}");
    assert!(
        calls.is_empty(),
        "newline output cannot satisfy the NUL record reader"
    );
    Ok(())
}

#[test]
fn capability_selector_preserves_diff_and_selected_command_failures() -> TestResult {
    let fixture = Fixture::new()?;
    let base = fixture.git(&["rev-parse", "HEAD"])?;
    fixture.write("docs/status/SUPPORT_TIERS.md", "selected\n")?;
    let head = fixture.commit()?;
    let script = capability_shell()?;
    let (output, calls) = capability_calls(&fixture, &script, "missing", &head, "0")?;
    assert!(
        !output.status.success(),
        "invalid diff cannot silently skip"
    );
    assert!(calls.is_empty());
    let (output, calls) = capability_calls(&fixture, &script, &base, &head, "23")?;
    assert_eq!(output.status.code(), Some(23), "{output:?}");
    assert_eq!(calls, "xtask capability-docs --check\n");
    let output = fixture.run(
        &format!("cargo() {{ if [ \"$*\" = 'policy qualification-scope paths' ]; then printf 'docs/status/SUPPORT_TIERS.md\\0'; return 17; fi; return 99; }}\n{script}"),
        &[
            ("BASE_SHA", &base),
            ("HEAD_SHA", &head),
            ("TMPDIR", ".git/selector-temp"),
        ],
        None,
    )?;
    assert_eq!(
        output.status.code(),
        Some(17),
        "partial inventory: {output:?}"
    );
    assert_eq!(
        fs::read_dir(fixture.root.join(".git/selector-temp"))?.count(),
        0
    );
    Ok(())
}

#[test]
fn capability_selector_selects_quoted_spec_paths() -> TestResult {
    let script = capability_shell()?;
    let mut missed = Vec::new();
    for path in [
        "docs/specs/quoted\".md",
        "docs/specs/line\nbreak.md",
        "docs/specs/tab\tname.md",
        "docs/specs/slash\\name.md",
    ] {
        let fixture = Fixture::new()?;
        let base = fixture.git(&["rev-parse", "HEAD"])?;
        fixture.write(path, "relevant spec path\n")?;
        let head = fixture.commit()?;
        assert!(fixture.detect(
            &shell("detect-docs-only")?,
            "pull_request",
            &base,
            &head,
            None
        )?);
        let (output, calls) = capability_calls(&fixture, &script, &base, &head, "0")?;
        assert!(output.status.success(), "{output:?}");
        if calls != CAPABILITY_CALLS {
            missed.push(format!("{path:?}: calls={calls:?}"));
        }
    }
    // Literal expectations retain the quote/newline regression from #10065.
    assert!(
        missed.is_empty(),
        "quoted relevant paths skipped: {missed:?}"
    );
    Ok(())
}

#[test]
fn capability_selector_keeps_empty_diff_and_both_rename_sides() -> TestResult {
    let script = capability_shell()?;
    let fixture = Fixture::new()?;
    let base = fixture.git(&["rev-parse", "HEAD"])?;
    let head = fixture.commit()?;
    let (output, calls) = capability_calls(&fixture, &script, &base, &head, "0")?;
    assert!(output.status.success(), "{output:?}");
    assert!(calls.is_empty(), "empty diff must not select a build");
    for (from, to, expected) in [
        ("docs/status/SUPPORT_TIERS.md", "docs/other.md", true),
        ("docs/other.md", "docs/LANGUAGE_ADAPTER_PREVIEW.md", true),
        ("docs/specs/quoted\".md", "docs/other.md", true),
        ("docs/other.md", "docs/specs/line\nbreak.md", true),
        ("docs/old.md", "docs/new.md", false),
    ] {
        let fixture = Fixture::new()?;
        fixture.write(from, "identical rename content\n")?;
        let base = fixture.commit()?;
        fs::create_dir_all(fixture.root.join(to).parent().ok_or("rename parent")?)?;
        fixture.git(&["mv", from, to])?;
        let head = fixture.commit()?;
        let (output, calls) = capability_calls(&fixture, &script, &base, &head, "0")?;
        assert!(output.status.success(), "{output:?}");
        assert_eq!(
            calls,
            if expected { CAPABILITY_CALLS } else { "" },
            "rename {from:?} -> {to:?}"
        );
    }
    let fixture = Fixture::new()?;
    let protected = fixture.git(&["rev-parse", "HEAD"])?;
    fixture.write("docs/specs/provisional.md", "Provisional specification\n")?;
    fixture.commit()?;
    fs::remove_file(fixture.root.join("docs/specs/provisional.md"))?;
    let base = fixture.commit()?;
    fixture.write("changelog.d/tip.md", "Documentation tip\n")?;
    let head = fixture.commit()?;
    let (output, calls) =
        capability_calls_for_cohort(&fixture, &script, &protected, &base, &head, "0")?;
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        calls, CAPABILITY_CALLS,
        "edit/revert prefix still owns its checks"
    );
    let producer = "cargo policy qualification-scope paths";
    assert_eq!(script.matches(producer).count(), 1);
    let mutant = script.replace(
        producer,
        "git diff --no-renames --name-only -z \"$BASE_SHA\" \"$HEAD_SHA\"",
    );
    assert_ne!(
        mutant, script,
        "the tip-only mutation must change production"
    );
    let (output, calls) =
        capability_calls_for_cohort(&fixture, &mutant, &protected, &base, &head, "0")?;
    assert!(output.status.success(), "{output:?}");
    assert_ne!(
        calls, CAPABILITY_CALLS,
        "the same oracle rejects tip-only selection"
    );
    Ok(())
}

struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new() -> TestResult<Self> {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "ripr-docs-routing-{}-{nonce}-{}",
            std::process::id(),
            NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(std::env::temp_dir())?;
        fs::create_dir(&root)?;
        let fixture = Self { root };
        fixture.git(&["init", "--object-format=sha1", "-b", "main"])?;
        fixture.git(&["config", "user.name", "Routing Fixture"])?;
        fixture.git(&["config", "user.email", "fixture@example.invalid"])?;
        fixture.git(&["config", "commit.gpgsign", "false"])?;
        fixture.write("seed.txt", "seed\n")?;
        fixture.commit()?;
        Ok(fixture)
    }

    fn command(&self, executable: &str) -> TestResult<Command> {
        let mut command = Command::new(executable);
        command
            .current_dir(&self.root)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").ok_or("PATH is available")?)
            .env("HOME", &self.root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("LC_ALL", "C");
        Ok(command)
    }

    fn output(&self, command: &mut Command) -> TestResult<Output> {
        // Files avoid pipe-buffer deadlocks while polling the child deadline.
        // Siblings cannot be accidentally staged, including during git init.
        let stdout = self.root.with_extension("stdout");
        let stderr = self.root.with_extension("stderr");
        let mut child = command
            .stdout(fs::File::create(&stdout)?)
            .stderr(fs::File::create(&stderr)?)
            .spawn()?;
        let started = std::time::Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if started.elapsed() < std::time::Duration::from_secs(15) => {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                result => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!(
                        "fixture subprocess timed out or could not be polled: {result:?}"
                    )
                    .into());
                }
            }
        };
        let output = Output {
            status,
            stdout: fs::read(&stdout)?,
            stderr: fs::read(&stderr)?,
        };
        fs::remove_file(stdout)?;
        fs::remove_file(stderr)?;
        Ok(output)
    }

    fn git(&self, args: &[&str]) -> TestResult<String> {
        let output = self.output(self.command("git")?.args(args))?;
        assert!(output.status.success(), "git {args:?}: {output:?}");
        Ok(String::from_utf8(output.stdout)?.trim().to_owned())
    }

    fn write(&self, path: &str, text: &str) -> TestResult {
        let path = self.root.join(path);
        fs::create_dir_all(path.parent().ok_or("fixture parent")?)?;
        fs::write(path, text)?;
        Ok(())
    }

    fn commit(&self) -> TestResult<String> {
        self.git(&["add", "--all"])?;
        self.git(&["commit", "-m", "fixture", "--allow-empty"])?;
        self.git(&["rev-parse", "HEAD"])
    }

    fn run(
        &self,
        script: &str,
        env: &[(&str, &str)],
        wrapper: Option<&Path>,
    ) -> TestResult<Output> {
        let output_file = self.root.join(".git/actions-output");
        let summary_file = self.root.join(".git/actions-summary");
        fs::write(&output_file, "")?;
        fs::write(&summary_file, "")?;
        let mut command = self.command("bash")?;
        command
            .args([
                "--noprofile",
                "--norc",
                "-e",
                "-o",
                "pipefail",
                "-c",
                script,
            ])
            .env("GITHUB_OUTPUT", output_file)
            .env("GITHUB_STEP_SUMMARY", summary_file)
            .envs(env.iter().copied());
        if let Some(wrapper) = wrapper {
            let mut paths = vec![wrapper.to_path_buf()];
            paths.extend(std::env::split_paths(
                &std::env::var_os("PATH").ok_or("PATH")?,
            ));
            command.env("PATH", std::env::join_paths(paths)?);
        }
        self.output(&mut command)
    }

    fn detect(
        &self,
        script: &str,
        event: &str,
        base: &str,
        head: &str,
        wrapper: Option<&Path>,
    ) -> TestResult<bool> {
        let output = self.run(
            script,
            &[
                ("EVENT_NAME", event),
                ("BASE_SHA", base),
                ("HEAD_SHA", head),
            ],
            wrapper,
        )?;
        assert!(
            output.status.success(),
            "detector must emit conservative output: {output:?}"
        );
        let outputs = fs::read_to_string(self.root.join(".git/actions-output"))?;
        let values = outputs
            .lines()
            .filter_map(|line| line.strip_prefix("docs_only="))
            .collect::<Vec<_>>();
        assert_eq!(values.len(), 1, "exactly one routing decision: {outputs}");
        assert!(
            matches!(values[0], "true" | "false"),
            "boolean routing output"
        );
        let summary = fs::read_to_string(self.root.join(".git/actions-summary"))?;
        assert!(
            !summary.trim().is_empty(),
            "detector must retain diagnostics"
        );
        Ok(values[0] == "true")
    }

    fn wrapper(&self, intervention: &str) -> TestResult<PathBuf> {
        let real_git = self.output(self.command("bash")?.args(["-c", "command -v git"]))?;
        assert!(real_git.status.success());
        let real_git = String::from_utf8(real_git.stdout)?;
        assert!(Path::new(real_git.trim()).is_absolute());
        let dir = self.root.join(".git/wrapper");
        fs::create_dir_all(&dir)?;
        let path = dir.join("git");
        let quoted_git = real_git.trim().replace('\'', "'\\''");
        fs::write(
            &path,
            format!("#!/bin/bash\n{intervention}\nexec '{quoted_git}' \"$@\"\n"),
        )?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
        Ok(dir)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
        let _ = fs::remove_file(self.root.with_extension("stdout"));
        let _ = fs::remove_file(self.root.with_extension("stderr"));
    }
}

#[test]
fn event_commit_bindings_are_exact_and_history_is_available() -> TestResult {
    let detector = job("detect-docs-only")?;
    let (step, _) = detector_step()?
        .split_once("        run: |\n")
        .ok_or("detector step")?;
    let (_, env) = step
        .split_once("        env:\n")
        .ok_or("detector step env")?;
    for binding in [
        "          EVENT_NAME: ${{ github.event_name }}",
        "          BASE_SHA: ${{ github.event.pull_request.base.sha || github.event.merge_group.base_sha }}",
        "          HEAD_SHA: ${{ github.event.pull_request.head.sha || github.event.merge_group.head_sha }}",
    ] {
        assert_eq!(
            env.lines().filter(|line| *line == binding).count(),
            1,
            "{binding}"
        );
    }
    assert_eq!(
        env.lines()
            .filter(|line| line.trim_start().starts_with("HEAD_SHA:"))
            .count(),
        1
    );
    assert_eq!(
        env.lines()
            .filter(|line| line.trim_start().starts_with("BASE_SHA:"))
            .count(),
        1
    );
    assert!(
        detector
            .lines()
            .any(|line| line == "          fetch-depth: 0")
    );
    Ok(())
}

#[test]
fn stale_event_base_and_synthetic_merge_checkout_use_pr_head() -> TestResult {
    let fixture = Fixture::new()?;
    let base = fixture.git(&["rev-parse", "HEAD"])?; // B
    fixture.git(&["checkout", "-b", "docs"])?;
    fixture.write("docs/change.md", "documentation\n")?;
    let head = fixture.commit()?; // D
    fixture.git(&["checkout", "main"])?;
    fixture.write("src/unrelated.rs", "fn later_main() {}\n")?;
    let later_main = fixture.commit()?; // C
    fixture.git(&["merge", "--no-ff", "docs", "-m", "synthetic PR checkout"])?; // M
    let merge = fixture.git(&["rev-parse", "HEAD"])?;
    assert_ne!(merge, head);
    assert_ne!(later_main, base);
    assert_eq!(fixture.git(&["merge-base", &base, &head])?, base);
    assert_eq!(
        fixture.git(&["diff", "--name-only", &format!("{base}...{head}")])?,
        "docs/change.md"
    );
    assert!(
        fixture
            .git(&["diff", "--name-only", &format!("{base}...HEAD")])?
            .contains("src/unrelated.rs")
    );
    let production = shell("detect-docs-only")?;
    assert!(fixture.detect(&production, "pull_request", &base, &head, None)?);
    // The merge queue classifies the queued commit the same way.
    assert!(fixture.detect(&production, "merge_group", &base, &head, None)?);
    let range = "\"$BASE_SHA\"...\"$HEAD_SHA\"";
    assert_eq!(
        production.matches(range).count(),
        1,
        "mutant targets actual diff range"
    );
    let mutant = production.replace(range, "\"$BASE_SHA\"...HEAD");
    // The same drift oracle rejects the historical checkout-based detector.
    assert!(!fixture.detect(&mutant, "pull_request", &base, &head, None)?);
    assert_eq!(
        fixture.git(&["rev-parse", "HEAD"])?,
        merge,
        "classification preserves integration checkout"
    );
    Ok(())
}

#[test]
fn spec_registration_surfaces_classify_as_docs_only() -> TestResult {
    let production = shell("detect-docs-only")?;
    for path in [
        "docs/spec-index.d/RIPR-SPEC-9999.md",
        "policy/doc-artifacts.d/RIPR-SPEC-9999.toml",
        ".ripr/traceability.d/9999-issue.toml",
        "changelog.d/9999-issue.md",
        "fixtures/rust-verdict-corpus/spec-scopes/RIPR-SPEC-9999.toml",
    ] {
        let fixture = Fixture::new()?;
        let base = fixture.git(&["rev-parse", "HEAD"])?;
        fixture.write(path, "registration\n")?;
        let head = fixture.commit()?;
        assert!(
            fixture.detect(&production, "pull_request", &base, &head, None)?,
            "expected docs_only for {path:?}"
        );
    }
    let fixture = Fixture::new()?;
    let base = fixture.git(&["rev-parse", "HEAD"])?;
    fixture.write("docs/spec-index.d/RIPR-SPEC-9999.md", "index\n")?;
    fixture.write("src/mixed.rs", "fn mixed() {}\n")?;
    let head = fixture.commit()?;
    assert!(
        !fixture.detect(&production, "pull_request", &base, &head, None)?,
        "mixed spec registration and product code must stay on full proof"
    );
    Ok(())
}

#[test]
fn agent_contract_markdown_requires_the_rust_lanes() -> TestResult {
    let production = shell("detect-docs-only")?;
    // Rust tests assert the exact prose of these files (#14986); a docs-only
    // classification would skip every lane that reads them.
    for path in [
        ".agents/skills/finish-pr/SKILL.md",
        ".claude/skills/finish-pr/SKILL.md",
        "docs/agent-context/review-conversations.md",
    ] {
        let fixture = Fixture::new()?;
        let base = fixture.git(&["rev-parse", "HEAD"])?;
        fixture.write(path, "asserted contract prose\n")?;
        let head = fixture.commit()?;
        assert!(
            !fixture.detect(&production, "pull_request", &base, &head, None)?,
            "agent-contract markdown must not be docs-only: {path}"
        );
    }
    // A plain markdown change still routes docs-only.
    for path in ["README.md", "docs/ordinary.md"] {
        let fixture = Fixture::new()?;
        let base = fixture.git(&["rev-parse", "HEAD"])?;
        fixture.write(path, "ordinary documentation\n")?;
        let head = fixture.commit()?;
        assert!(
            fixture.detect(&production, "pull_request", &base, &head, None)?,
            "plain markdown must stay docs-only: {path}"
        );
    }
    Ok(())
}

#[test]
fn filename_records_deletions_and_both_sides_of_renames_are_classified() -> TestResult {
    let production = shell("detect-docs-only")?;
    for (path, expected) in [
        ("docs/ordinary.md", true),
        ("docs/specs/data.json", true),
        ("docs/handoffs/data.txt", true),
        ("docs/a\nfile.md", true),
        ("docs/tab\tquote\"slash\\.md", true),
        ("docs/looks.md\nsource.rs", false),
        ("src/main.rs", false),
        ("CHANGELOG.md", false),
        ("docs/OUTPUT_SCHEMA.md", false),
        ("Cargo.toml", false),
        ("Cargo.lock", false),
        ("crates/ripr/Cargo.toml", false),
    ] {
        let fixture = Fixture::new()?;
        let base = fixture.git(&["rev-parse", "HEAD"])?;
        fixture.write(path, "content\n")?;
        let head = fixture.commit()?;
        assert_eq!(
            fixture.detect(&production, "pull_request", &base, &head, None)?,
            expected,
            "added {path:?}"
        );
        fs::remove_file(fixture.root.join(path))?;
        let deleted = fixture.commit()?;
        assert_eq!(
            fixture.detect(&production, "pull_request", &head, &deleted, None)?,
            expected,
            "deleted {path:?}"
        );
    }
    for (from, to, expected) in [
        ("old.md", "new.md", true),
        ("old.md", "src/new.rs", false),
        ("src/old.rs", "new.md", false),
        ("old.md", "CHANGELOG.md", false),
        ("CHANGELOG.md", "new.md", false),
        ("old.md", "docs/OUTPUT_SCHEMA.md", false),
        ("docs/OUTPUT_SCHEMA.md", "new.md", false),
    ] {
        let fixture = Fixture::new()?;
        fixture.write(from, "unchanged rename payload\n")?;
        let base = fixture.commit()?;
        fs::create_dir_all(fixture.root.join(to).parent().ok_or("rename parent")?)?;
        fixture.git(&["mv", from, to])?;
        let head = fixture.commit()?;
        assert_eq!(
            fixture.detect(&production, "pull_request", &base, &head, None)?,
            expected,
            "rename {from} -> {to}"
        );
    }
    Ok(())
}

#[test]
fn invalid_identities_empty_diff_and_non_pr_events_use_full_proof() -> TestResult {
    let fixture = Fixture::new()?;
    let base = fixture.git(&["rev-parse", "HEAD"])?;
    fixture.write("change.md", "docs\n")?;
    let head = fixture.commit()?;
    let production = shell("detect-docs-only")?;
    let missing = "ffffffffffffffffffffffffffffffffffffffff";
    let blob = fixture.git(&["rev-parse", "HEAD:change.md"])?;
    for invalid in [
        "",
        "HEAD",
        "--all",
        "not-a-sha",
        &head[..12],
        missing,
        &blob,
    ] {
        assert!(
            !fixture.detect(&production, "pull_request", invalid, &head, None)?,
            "invalid base {invalid}"
        );
        assert!(
            !fixture.detect(&production, "pull_request", &base, invalid, None)?,
            "invalid head {invalid}"
        );
    }
    assert!(!fixture.detect(&production, "pull_request", &head, &head, None)?);
    fixture.write("src/mixed.rs", "fn mixed() {}\n")?;
    let mixed = fixture.commit()?;
    assert!(!fixture.detect(&production, "pull_request", &base, &mixed, None)?);
    for event in ["push", "workflow_dispatch"] {
        assert!(
            !fixture.detect(&production, event, &base, &head, None)?,
            "{event}"
        );
    }
    Ok(())
}

#[test]
fn missing_disjoint_ambiguous_merge_bases_and_partial_diff_fail_closed() -> TestResult {
    let fixture = Fixture::new()?;
    let base = fixture.git(&["rev-parse", "HEAD"])?;
    fixture.write("change.md", "docs\n")?;
    let head = fixture.commit()?;
    let production = shell("detect-docs-only")?;
    assert!(fixture.detect(&production, "pull_request", &base, &head, None)?);
    let shallow = fixture.wrapper("if [ \"$1\" = rev-parse ] && [ \"$2\" = --is-shallow-repository ]; then echo true; exit 0; fi")?;
    assert!(!fixture.detect(&production, "pull_request", &base, &head, Some(&shallow))?);
    let wrapper = fixture.wrapper("if [ \"$1\" = merge-base ]; then exit 2; fi")?;
    assert!(!fixture.detect(&production, "pull_request", &base, &head, Some(&wrapper))?);
    let wrapper =
        fixture.wrapper("if [ \"$1\" = diff ]; then printf 'partial.md\\0'; exit 23; fi")?;
    assert!(!fixture.detect(&production, "pull_request", &base, &head, Some(&wrapper))?);
    let tree = fixture.git(&["rev-parse", "HEAD^{tree}"])?;
    let disjoint = fixture.git(&["commit-tree", &tree, "-m", "unrelated root"])?;
    assert!(!fixture.detect(&production, "pull_request", &disjoint, &head, None)?);
    let left = fixture.git(&["commit-tree", &tree, "-p", &base, "-m", "left"])?;
    let right = fixture.git(&["commit-tree", &tree, "-p", &base, "-m", "right"])?;
    let merge_left = fixture.git(&[
        "commit-tree",
        &tree,
        "-p",
        &left,
        "-p",
        &right,
        "-m",
        "left merge",
    ])?;
    // Whichever best base Git chooses, a docs diff would otherwise pass.
    fixture.write("ambiguous.md", "requires a unique comparison base\n")?;
    fixture.commit()?;
    let changed_tree = fixture.git(&["rev-parse", "HEAD^{tree}"])?;
    let merge_right = fixture.git(&[
        "commit-tree",
        &changed_tree,
        "-p",
        &right,
        "-p",
        &left,
        "-m",
        "right merge",
    ])?;
    let bases = fixture.git(&["merge-base", "--all", &merge_left, &merge_right])?;
    assert_eq!(bases.lines().count(), 2, "real criss-cross fixture");
    assert_eq!(
        fixture.git(&[
            "diff",
            "--name-only",
            &format!("{merge_left}...{merge_right}")
        ])?,
        "ambiguous.md",
        "without unique-base validation this would look docs-only"
    );
    assert!(!fixture.detect(&production, "pull_request", &merge_left, &merge_right, None)?);
    Ok(())
}

// The result step is Linux runner shell; macOS bash 3.2 rejects `${LABEL_NAME,,}`.
#[cfg(target_os = "linux")]
fn routed_result(
    fixture: &Fixture,
    event: &str,
    detector: &str,
    docs: &str,
    docs_gate: &str,
    heavy: &str,
) -> TestResult<bool> {
    routed_result_admitted(
        fixture,
        event,
        detector,
        docs,
        docs_gate,
        heavy,
        ("success", "admitted"),
    )
}

#[cfg(target_os = "linux")]
fn routed_result_admitted(
    fixture: &Fixture,
    event: &str,
    detector: &str,
    docs: &str,
    docs_gate: &str,
    heavy: &str,
    admission: (&str, &str),
) -> TestResult<bool> {
    // The extension verdict runs for admitted PR and merge-group requests;
    // push/dispatch summaries do not require extension qualification.
    let vscode = if admission == ("success", "admitted") {
        "success"
    } else {
        "skipped"
    };
    routed_result_with_vscode(
        fixture,
        event,
        detector,
        docs,
        docs_gate,
        heavy,
        (admission.0, admission.1, vscode),
    )
}

#[cfg(target_os = "linux")]
fn routed_result_with_vscode(
    fixture: &Fixture,
    event: &str,
    detector: &str,
    docs: &str,
    docs_gate: &str,
    heavy: &str,
    (admission_result, admission_status, vscode): (&str, &str, &str),
) -> TestResult<bool> {
    let source = result_step()?;
    let (setup, _) = source.split_once("        run: |\n").ok_or("result step")?;
    let (_, bindings) = setup.split_once("        env:\n").ok_or("result env")?;
    let mut env = bindings
        .lines()
        .filter_map(|line| {
            line.strip_prefix("          ")
                .and_then(|line| line.split_once(':'))
                .map(|(key, _)| (key, ""))
        })
        .collect::<Vec<_>>();
    assert!(env.len() >= 20, "actual result env is initialized");
    let formatting = "rustfmt-v1:EffortlessMetrics/ripr-swarm:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa:100:1:1.100.0";
    env.extend([
        ("EVENT_NAME", event),
        // The absent protected-base capability keeps the bootstrap H and all
        // merge groups on the existing full-qualification verdict matrix.
        ("PROOF_PHASE", "qualification"),
        ("EXPECTED_FORMATTING_RECEIPT", formatting),
        (
            "FORMATTING_RECEIPT",
            if docs == "true" { "" } else { formatting },
        ),
        ("TRUSTED_ADMISSION_GENERATION", ""),
        ("SOURCE_REVIEW_RESULT", "success"),
        // A pull_request result is a qualification only for an explicit
        // merge-ready request; other labels are exercised separately.
        (
            "LABEL_NAME",
            if event == "pull_request" {
                "merge-ready"
            } else {
                ""
            },
        ),
        // Manual/push positives represent the independent main authority;
        // diagnostic branch/tag refusal is exercised by routed_dispatch_result.
        (
            "WORKFLOW_REF",
            if event == "pull_request" {
                "refs/pull/10/merge"
            } else {
                "refs/heads/main"
            },
        ),
        ("DOCS_DETECT_RESULT", detector),
        ("DOCS_ONLY", docs),
        ("DOCS_GATE_RESULT", docs_gate),
        ("TARGET", "github"),
        ("ROUTE_RESULT", "success"),
        ("GITHUB_RESULT", heavy),
        // The hosted route runs its nextest step in the sharded job (#10507); a
        // green hosted gates job stands for a green sharded job in these fixtures.
        ("GITHUB_TESTS_RESULT", heavy),
        // The H-only policy preflight (#17438) never runs in a qualification phase.
        ("ADMISSION_POLICY_RESULT", "skipped"),
        // This fixture isolates aggregate selection. The actual late shell and
        // its changing API inputs run in routed_dispatch_result.rs.
        (
            "ELIGIBILITY_RESULT",
            if admission_result == "success" && admission_status == "admitted" {
                "success"
            } else {
                "skipped"
            },
        ),
        ("VSCODE_CHECK_RESULT", vscode),
        ("ADMISSION_RESULT", admission_result),
        ("ADMISSION_STATUS", admission_status),
    ]);
    let output = fixture.run(&shell("result")?, &env, None)?;
    let summary = fs::read_to_string(fixture.root.join(".git/actions-summary"))?;
    assert!(
        summary.contains("- status:"),
        "shell reached result decision, not a setup error: {output:?}"
    );
    assert_eq!(
        output.status.success(),
        summary.contains("- status: `pass`"),
        "{summary}"
    );
    Ok(output.status.success())
}

#[test]
fn actual_result_block_treats_other_labels_as_a_nonrequest_that_never_qualifies() -> TestResult {
    let source = job("result")?;
    // The step keeps the label-aware nonrequest branch ahead of every
    // qualification decision; the job name (policy-pinned) then differs from
    // the required context, so this pass can never satisfy branch protection.
    let (_, run) = result_step()?
        .split_once("        run: |\n")
        .ok_or("result step")?;
    let first_decision = run
        .lines()
        .find(|line| line.trim_start().starts_with("if ["))
        .ok_or("first decision")?;
    assert!(
        first_decision.contains("\"${LABEL_NAME,,}\" != \"merge-ready\""),
        "{first_decision}"
    );
    assert!(source.contains("'Merge-ready Nonrequest'"));
    Ok(())
}

// The result step is Linux runner shell; macOS bash 3.2 rejects `${LABEL_NAME,,}`.
#[cfg(target_os = "linux")]
#[test]
fn actual_result_block_fails_pr_and_merge_group_without_successful_extension_verdict() -> TestResult
{
    let fixture = Fixture::new()?;
    for event in ["pull_request", "merge_group"] {
        assert!(routed_result_with_vscode(
            &fixture,
            event,
            "success",
            "true",
            "success",
            "skipped",
            ("success", "admitted", "success"),
        )?);
        for outcome in ["failure", "cancelled", "skipped", ""] {
            assert!(
                !routed_result_with_vscode(
                    &fixture,
                    event,
                    "success",
                    "true",
                    "success",
                    "skipped",
                    ("success", "admitted", outcome),
                )?,
                "{event}: a {outcome:?} extension verdict must fail the Result"
            );
        }
    }
    Ok(())
}

// The result step is Linux runner shell; macOS bash 3.2 rejects `${LABEL_NAME,,}`.
#[cfg(target_os = "linux")]
#[test]
fn actual_result_block_requires_successful_detection_and_selected_proof() -> TestResult {
    let fixture = Fixture::new()?;
    assert!(routed_result(
        &fixture,
        "pull_request",
        "success",
        "true",
        "success",
        "skipped"
    )?);
    for failed in ["failure", "cancelled", "skipped"] {
        assert!(!routed_result(
            &fixture,
            "pull_request",
            failed,
            "true",
            "success",
            "success"
        )?);
        assert!(!routed_result(
            &fixture,
            "pull_request",
            "success",
            "true",
            failed,
            "success"
        )?);
    }
    // Candidate admission is a required input: a refused, missing or failed
    // admission cannot be rescued by a green selected proof.
    for (result, status) in [
        ("success", "refused"),
        ("success", ""),
        ("failure", "admitted"),
        ("skipped", "admitted"),
    ] {
        assert!(!routed_result_admitted(
            &fixture,
            "pull_request",
            "success",
            "false",
            "skipped",
            "success",
            (result, status)
        )?);
    }
    assert!(!routed_result_admitted(
        &fixture,
        "pull_request",
        "success",
        "false",
        "skipped",
        "success",
        ("success", "not_applicable")
    )?);
    for event in ["push", "workflow_dispatch"] {
        for docs in ["false", "true"] {
            assert!(!routed_result(
                &fixture, event, "success", docs, "success", "skipped"
            )?);
            assert!(routed_result(
                &fixture, event, "success", docs, "skipped", "success"
            )?);
        }
    }
    Ok(())
}

// #12252: the extension e2e is a reusable-workflow job of the same run, so the
// Result reads its own run's `needs` results. The verdict step and the surface
// selection are executed here, not only pinned as text.
fn run_vscode_verdict(select: &str, selected: &str, e2e: &str) -> TestResult<bool> {
    let fixture = Fixture::new()?;
    let env = [
        ("SELECT_RESULT", select),
        ("SELECTED", selected),
        ("E2E_RESULT", e2e),
    ];
    Ok(fixture
        .run(&vscode_step_shell()?, &env, None)?
        .status
        .success())
}

#[test]
fn extension_e2e_verdict_passes_only_for_a_succeeded_selected_run_or_an_unselected_skip()
-> TestResult {
    assert!(run_vscode_verdict("success", "true", "success")?);
    assert!(run_vscode_verdict("success", "false", "skipped")?);
    for (select, selected, e2e) in [
        // selection itself did not conclude
        ("failure", "false", "skipped"),
        ("cancelled", "false", "skipped"),
        ("skipped", "false", "skipped"),
        ("skipped", "true", "success"),
        ("", "", ""),
        // selected but the e2e did not succeed
        ("success", "true", "failure"),
        ("success", "true", "cancelled"),
        ("success", "true", "skipped"),
        ("success", "true", ""),
        // unselected but the e2e ran, or anything unrecognised
        ("success", "false", "success"),
        ("success", "false", "failure"),
        ("success", "false", ""),
        ("success", "", "skipped"),
        ("success", "", "success"),
        ("success", "maybe", "success"),
    ] {
        assert!(
            !run_vscode_verdict(select, selected, e2e)?,
            "select={select:?} selected={selected:?} e2e={e2e:?} must fail the Result"
        );
    }
    Ok(())
}

fn vscode_select(fixture: &Fixture, base: &str, head: &str, labels: &str) -> TestResult<String> {
    vscode_select_subject(fixture, "pull_request", base, head, "", "", labels)
}

fn vscode_select_subject(
    fixture: &Fixture,
    event: &str,
    pr_base: &str,
    pr_head: &str,
    group_base: &str,
    group_head: &str,
    labels: &str,
) -> TestResult<String> {
    if event == "merge_group" {
        let remotes = fixture.git(&["remote"])?;
        if !remotes.lines().any(|name| name == "origin") {
            fixture.git(&["remote", "add", "origin", "."])?;
        }
    }
    vscode_select_env(
        fixture,
        &shell("vscode-select")?,
        &[
            ("EVENT_NAME", event),
            ("BASE_SHA", pr_base),
            ("HEAD_SHA", pr_head),
            ("GROUP_BASE_SHA", group_base),
            ("GROUP_BASE_REF", "refs/heads/main"),
            ("GROUP_HEAD_SHA", group_head),
            ("LABELS", labels),
        ],
        None,
    )
}

fn vscode_select_env(
    fixture: &Fixture,
    script: &str,
    env: &[(&str, &str)],
    wrapper: Option<&Path>,
) -> TestResult<String> {
    let output = fixture.run(script, env, wrapper)?;
    assert!(
        output.status.success(),
        "selection must not fail: {output:?}"
    );
    let outputs = fs::read_to_string(fixture.root.join(".git/actions-output"))?;
    let values = outputs
        .lines()
        .filter_map(|line| line.strip_prefix("selected="))
        .collect::<Vec<_>>();
    assert_eq!(values.len(), 1, "exactly one selection output: {outputs}");
    Ok(values[0].to_owned())
}

fn extension_history_acquire(
    fixture: &Fixture,
    script: &str,
    base: &str,
    head: &str,
    source: &Path,
) -> TestResult<String> {
    let temporary = fixture.root.join(".git/extension-history");
    fs::create_dir_all(&temporary)?;
    let rewrite = format!("url.file://{}.insteadOf", source.display());
    let output = fixture.run(
        script,
        &[
            ("SERVER_URL", "https://github.com"),
            ("REPOSITORY", "EffortlessMetrics/ripr-swarm"),
            ("BASE_SHA", base),
            ("HEAD_SHA", head),
            ("RUNNER_TEMP", temporary.to_str().ok_or("temporary path")?),
            ("GIT_ALLOW_PROTOCOL", "file"),
            ("GIT_CONFIG_COUNT", "1"),
            ("GIT_CONFIG_KEY_0", &rewrite),
            (
                "GIT_CONFIG_VALUE_0",
                "https://github.com/EffortlessMetrics/ripr-swarm.git",
            ),
        ],
        None,
    )?;
    assert!(output.status.success(), "history acquisition: {output:?}");
    let outputs = fs::read_to_string(fixture.root.join(".git/actions-output"))?;
    if outputs.is_empty() {
        return Ok(String::new());
    }
    assert_eq!(outputs.lines().count(), 1, "one complete history output");
    Ok(outputs
        .trim_end()
        .strip_prefix("git_dir=")
        .ok_or("history output")?
        .to_owned())
}

fn extension_history_select(
    fixture: &Fixture,
    history: &str,
    event: &str,
    base: &str,
    head: &str,
) -> TestResult<String> {
    let rewrite = format!("url.file://{}.insteadOf", fixture.root.display());
    vscode_select_env(
        fixture,
        &shell("vscode-select")?,
        &[
            ("EXTENSION_GIT_DIR", history),
            ("EVENT_NAME", event),
            ("BASE_SHA", base),
            ("HEAD_SHA", head),
            ("GROUP_BASE_SHA", base),
            ("GROUP_HEAD_SHA", head),
            ("GROUP_BASE_REF", "refs/heads/main"),
            ("LABELS", ""),
            ("GIT_ALLOW_PROTOCOL", "file"),
            ("GIT_CONFIG_COUNT", "1"),
            ("GIT_CONFIG_KEY_0", &rewrite),
            (
                "GIT_CONFIG_VALUE_0",
                "https://github.com/EffortlessMetrics/ripr-swarm.git",
            ),
        ],
        None,
    )
}

#[cfg(target_os = "linux")]
fn extension_history_has_only_commits_and_trees(
    fixture: &Fixture,
    history: &str,
) -> TestResult<bool> {
    let objects = fixture.git(&[
        "--git-dir",
        history,
        "cat-file",
        "--batch-all-objects",
        "--batch-check=%(objecttype)",
    ])?;
    assert!(objects.lines().any(|kind| kind == "commit"));
    assert!(objects.lines().any(|kind| kind == "tree"));
    Ok(objects
        .lines()
        .all(|kind| matches!(kind, "commit" | "tree")))
}

// The fetch step is Linux runner shell and needs GNU `timeout`, which macOS lacks.
#[cfg(target_os = "linux")]
#[test]
fn extension_blobless_history_preserves_selection_and_fresh_prefix_settlement() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.git(&["config", "uploadpack.allowFilter", "true"])?;
    fixture.git(&["config", "uploadpack.allowAnySHA1InWant", "true"])?;
    let protected = fixture.git(&["rev-parse", "HEAD"])?;
    fixture.git(&["checkout", "-b", "extension-prefix"])?;
    fixture.write("editors/vscode/line\nbreak.ts", "export {};\n")?;
    let base = fixture.commit()?;
    fixture.write("README.md", "documentation tail\n")?;
    let head = fixture.commit()?;
    let fetch = step_shell(extension_step(
        "Fetch exact extension comparison history without blobs",
    )?)?;
    let history = extension_history_acquire(&fixture, &fetch, &base, &head, &fixture.root)?;
    assert!(!history.is_empty());
    assert_eq!(
        fixture.git(&["--git-dir", &history, "rev-parse", "--is-bare-repository"])?,
        "true"
    );
    for (event, expected) in [("pull_request", "false"), ("merge_group", "true")] {
        assert_eq!(
            extension_history_select(&fixture, &history, event, &base, &head)?,
            expected
        );
        assert_eq!(
            vscode_select_subject(&fixture, event, &base, &head, &base, &head, "")?,
            expected,
            "full-checkout and bare paths must retain the same selection"
        );
        assert!(extension_history_has_only_commits_and_trees(
            &fixture, &history
        )?);
    }
    // The same prepared history must observe a destination that settles later.
    fixture.git(&["update-ref", "refs/heads/main", &base])?;
    assert_eq!(
        extension_history_select(&fixture, &history, "merge_group", &base, &head)?,
        "false"
    );
    fixture.git(&["checkout", "-b", "diverged", &protected])?;
    fixture.write("other.txt", "unrelated destination change\n")?;
    let diverged = fixture.commit()?;
    fixture.git(&["update-ref", "refs/heads/main", &diverged])?;
    assert_eq!(
        extension_history_select(&fixture, &history, "merge_group", &base, &head)?,
        "true"
    );
    assert!(extension_history_has_only_commits_and_trees(
        &fixture, &history
    )?);
    // Prove the no-blob oracle observes transport, not just a filter spelling.
    let unfiltered = fetch.replace("--filter=blob:none ", "");
    assert_ne!(unfiltered, fetch);
    let unfiltered = extension_history_acquire(&fixture, &unfiltered, &base, &head, &fixture.root)?;
    assert!(!extension_history_has_only_commits_and_trees(
        &fixture,
        &unfiltered
    )?);
    Ok(())
}

#[test]
fn extension_history_misses_retain_full_checkout_and_conservative_selection() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.git(&["config", "uploadpack.allowFilter", "true"])?;
    let base = fixture.git(&["rev-parse", "HEAD"])?;
    fixture.write("README.md", "documentation\n")?;
    let head = fixture.commit()?;
    let fetch = step_shell(extension_step(
        "Fetch exact extension comparison history without blobs",
    )?)?;
    for (base, head, source) in [
        ("--upload-pack=bad", head.as_str(), fixture.root.clone()),
        (base.as_str(), "invalid", fixture.root.clone()),
        (base.as_str(), head.as_str(), fixture.root.join("missing")),
    ] {
        assert!(extension_history_acquire(&fixture, &fetch, base, head, &source)?.is_empty());
    }
    assert_eq!(vscode_select(&fixture, &base, &head, "")?, "false");
    assert_eq!(
        extension_history_select(
            &fixture,
            "/missing-extension-history",
            "pull_request",
            &base,
            &head,
        )?,
        "true"
    );
    let selection = job("vscode-select")?;
    assert!(selection.contains("        if: '!steps.extension_history.outputs.git_dir'\n"));
    assert!(selection.contains("          fetch-depth: 0\n"));
    assert!(selection.contains("          persist-credentials: false\n"));
    assert!(
        selection.contains(
            "          EXTENSION_GIT_DIR: ${{ steps.extension_history.outputs.git_dir }}\n"
        )
    );
    assert!(fetch.lines().any(|line| {
        line.trim_start()
            .starts_with("timeout --kill-after=5s 120s git ")
    }));
    assert!(!selection.contains("GH_TOKEN"));
    assert!(!selection.contains("GITHUB_TOKEN"));
    Ok(())
}

fn require_equal<A, B>(actual: A, expected: B, context: &str) -> TestResult
where
    A: PartialEq<B> + std::fmt::Debug,
    B: std::fmt::Debug,
{
    if actual != expected {
        return Err(format!("{context}: expected {expected:?}, got {actual:?}").into());
    }
    Ok(())
}

#[test]
fn extension_queue_selection_includes_a_speculative_prefix() -> TestResult {
    let fixture = Fixture::new()?;
    let base = fixture.git(&["rev-parse", "HEAD"])?;
    fixture.git(&["checkout", "-b", "lower"])?;
    fixture.write("editors/vscode/src/extension.ts", "export {};\n")?;
    let lower = fixture.commit()?;
    fixture.git(&["checkout", "-b", "upper"])?;
    fixture.write("README.md", "upper documentation\n")?;
    let group = fixture.commit()?;
    require_equal(
        fixture.git(&["merge-base", "--all", "main", &group])?,
        base,
        "unexpected selector or fixture result",
    )?;
    require_equal(
        vscode_select(&fixture, &lower, &group, "")?,
        "false",
        "unexpected selector or fixture result",
    )?;
    require_equal(
        vscode_select_subject(&fixture, "merge_group", &lower, &group, &lower, &group, "")?,
        "true",
        "the event base is the speculative lower G, not protected main",
    )?;

    let production = shell("vscode-select")?;
    let weakened = production.replace("BASE_SHA=\"$destination_sha\"", ":");
    if weakened == production {
        return Err("the destination binding must exist".into());
    }
    require_equal(
        vscode_select_env(
            &fixture,
            &weakened,
            &[
                ("EVENT_NAME", "merge_group"),
                ("GROUP_BASE_SHA", &lower),
                ("GROUP_BASE_REF", "refs/heads/main"),
                ("GROUP_HEAD_SHA", &group),
                ("LABELS", ""),
            ],
            None,
        )?,
        "false",
        "restoring the event-base range loses the lower extension change",
    )?;
    Ok(())
}

#[test]
fn extension_queue_selection_follows_prefix_settlement_and_destination_divergence() -> TestResult {
    let fixture = Fixture::new()?;
    let base = fixture.git(&["rev-parse", "HEAD"])?;
    fixture.git(&["checkout", "-b", "lower"])?;
    fixture.write("editors/vscode/src/extension.ts", "export {};\n")?;
    let lower = fixture.commit()?;
    fixture.git(&["checkout", "-b", "upper"])?;
    fixture.write("README.md", "upper documentation\n")?;
    let group = fixture.commit()?;

    // A settled prefix is now protected source, not an unlanded extension diff.
    // Keep the local tracking ref stale to require a fresh destination fetch.
    fixture.git(&["update-ref", "refs/remotes/origin/main", &base])?;
    fixture.git(&["update-ref", "refs/heads/main", &lower])?;
    require_equal(
        vscode_select_subject(&fixture, "merge_group", &lower, &group, &lower, &group, "")?,
        "false",
        "unexpected selector or fixture result",
    )?;

    let lower_tree = fixture.git(&["rev-parse", &format!("{lower}^{{tree}}")])?;
    let recreated = fixture.git(&[
        "commit-tree",
        &lower_tree,
        "-p",
        &base,
        "-m",
        "recreated prefix",
    ])?;
    if recreated == lower {
        return Err("the recreated prefix needs a distinct commit".into());
    }
    fixture.git(&["update-ref", "refs/heads/main", &recreated])?;
    require_equal(
        vscode_select_subject(&fixture, "merge_group", &lower, &group, &lower, &group, "")?,
        "true",
        "equal prefix trees do not establish that G descends from the landed prefix",
    )?;

    // An unrelated destination advance cannot hide the unlanded prefix.
    fixture.git(&["checkout", "-b", "diverged", &base])?;
    fixture.write("other.txt", "unrelated destination change\n")?;
    let diverged = fixture.commit()?;
    fixture.git(&["update-ref", "refs/heads/main", &diverged])?;
    require_equal(
        vscode_select_subject(&fixture, "merge_group", &lower, &group, &lower, &group, "")?,
        "true",
        "unexpected selector or fixture result",
    )?;
    Ok(())
}

#[test]
fn extension_queue_selection_requires_a_readable_destination_ref() -> TestResult {
    let fixture = Fixture::new()?;
    let base = fixture.git(&["rev-parse", "HEAD"])?;
    fixture.git(&["checkout", "-b", "docs"])?;
    fixture.write("README.md", "documentation\n")?;
    let group = fixture.commit()?;
    require_equal(
        vscode_select_subject(&fixture, "merge_group", &base, &group, &base, &group, "")?,
        "false",
        "a complete docs-only group remains unselected",
    )?;
    let script = shell("vscode-select")?;
    fixture.git(&["tag", "main", &base])?;
    for reference in [
        "",
        "refs/tags/main",
        "refs/heads/missing",
        "refs/heads/bad ref",
    ] {
        require_equal(
            vscode_select_env(
                &fixture,
                &script,
                &[
                    ("EVENT_NAME", "merge_group"),
                    ("GROUP_BASE_SHA", &base),
                    ("GROUP_BASE_REF", reference),
                    ("GROUP_HEAD_SHA", &group),
                    ("LABELS", ""),
                ],
                None,
            )?,
            "true",
            &format!("unknown destination {reference:?} cannot omit extension proof"),
        )?;
    }
    require_equal(
        vscode_select_subject(&fixture, "merge_group", &base, &group, &base, &group, "")?,
        "false",
        "leave a valid cached FETCH_HEAD before the failed-read control",
    )?;
    let wrapper = fixture.wrapper("if [ \"$1\" = fetch ]; then exit 1; fi")?;
    require_equal(
        vscode_select_env(
            &fixture,
            &script,
            &[
                ("EVENT_NAME", "merge_group"),
                ("GROUP_BASE_SHA", &base),
                ("GROUP_BASE_REF", "refs/heads/main"),
                ("GROUP_HEAD_SHA", &group),
                ("LABELS", ""),
            ],
            Some(&wrapper),
        )?,
        "true",
        "a failed fetch cannot reuse cached destination state",
    )?;
    fixture.git(&["checkout", "--orphan", "disconnected"])?;
    let disconnected = fixture.commit()?;
    fixture.git(&["update-ref", "refs/heads/main", &disconnected])?;
    require_equal(
        vscode_select_subject(&fixture, "merge_group", &base, &group, &base, &group, "")?,
        "true",
        "unexpected selector or fixture result",
    )?;
    if !fs::read_to_string(fixture.root.join(".git/actions-summary"))?
        .contains("unavailable_merge_base")
    {
        return Err("the selector must report unavailable merge history".into());
    }
    Ok(())
}

#[test]
fn extension_queue_selection_refuses_ambiguous_destination_ancestry() -> TestResult {
    let fixture = Fixture::new()?;
    let base = fixture.git(&["rev-parse", "HEAD"])?;
    fixture.git(&["checkout", "-b", "left"])?;
    fixture.write("left.txt", "left\n")?;
    let left = fixture.commit()?;
    fixture.git(&["checkout", "-b", "right", &base])?;
    fixture.write("right.txt", "right\n")?;
    let right = fixture.commit()?;
    let tree = fixture.git(&["rev-parse", &format!("{right}^{{tree}}")])?;
    let destination = fixture.git(&[
        "commit-tree",
        &tree,
        "-p",
        &left,
        "-p",
        &right,
        "-m",
        "destination",
    ])?;
    let group = fixture.git(&[
        "commit-tree",
        &tree,
        "-p",
        &right,
        "-p",
        &left,
        "-m",
        "group",
    ])?;
    fixture.git(&["update-ref", "refs/heads/main", &destination])?;
    require_equal(
        fixture
            .git(&["merge-base", "--all", &destination, &group])?
            .lines()
            .count(),
        2,
        "the fixture must contain two real merge bases",
    )?;
    require_equal(
        vscode_select_subject(&fixture, "merge_group", &base, &group, &right, &group, "")?,
        "true",
        "unexpected selector or fixture result",
    )?;
    if !fs::read_to_string(fixture.root.join(".git/actions-summary"))?
        .contains("ambiguous_merge_base")
    {
        return Err("selection must refuse the ambiguity, not rely on an empty diff".into());
    }
    Ok(())
}

#[test]
fn extension_queue_selection_keeps_shallow_destination_history_unknown() -> TestResult {
    let source = Fixture::new()?;
    let base = source.git(&["rev-parse", "HEAD"])?;
    source.git(&["checkout", "-b", "docs"])?;
    source.write("README.md", "documentation\n")?;
    let group = source.commit()?;
    let shallow = Fixture::new()?;
    shallow.git(&[
        "remote",
        "add",
        "origin",
        &format!("file://{}", source.root.display()),
    ])?;
    shallow.git(&["fetch", "--depth=1", "origin", "refs/heads/docs"])?;
    shallow.git(&["checkout", "--detach", "FETCH_HEAD"])?;
    require_equal(
        shallow.git(&["rev-parse", "--is-shallow-repository"])?,
        "true",
        "unexpected selector or fixture result",
    )?;
    require_equal(
        vscode_select_subject(&shallow, "merge_group", &base, &group, &base, &group, "")?,
        "true",
        "incomplete ancestry cannot justify omitting the selected proof",
    )?;
    Ok(())
}

#[test]
fn extension_jobs_and_verdict_admit_queue_requests_without_a_merge_ready_label() -> TestResult {
    let fixture = Fixture::new()?;
    let (_, verdict) = job("result")?
        .split_once("      - name: Require the extension e2e result for the admitted head\n")
        .ok_or("extension verdict step")?;
    for source in [job("vscode-select")?, verdict] {
        let condition = source
            .lines()
            .find_map(|line| line.trim_start().strip_prefix("if: "))
            .ok_or("production selection condition")?;
        for (event, label, result, status, expected) in [
            ("merge_group", "", "success", "admitted", true),
            ("pull_request", "merge-ready", "success", "admitted", true),
            ("pull_request", "vscode", "success", "admitted", false),
            ("merge_group", "", "failure", "admitted", false),
            ("merge_group", "", "success", "refused", false),
            ("merge_group", "", "success", "not_applicable", false),
            ("push", "", "success", "admitted", false),
            ("workflow_dispatch", "", "success", "admitted", false),
        ] {
            for (phase, repository) in
                ["qualification", "admission", ""]
                    .into_iter()
                    .flat_map(|phase| {
                        ["EffortlessMetrics/ripr-swarm", "EffortlessMetrics/ripr"]
                            .map(move |repository| (phase, repository))
                    })
            {
                // These production predicates use only string equality, conjunction,
                // disjunction and parentheses, whose decisions match Bash [[ ... ]].
                // The repository guard admits ripr-swarm only (policy/repository-guard.toml).
                let expression = condition
                    .replace("github.repository", &format!("'{repository}'"))
                    .replace("needs.admission.result", &format!("'{result}'"))
                    .replace("needs.admission.outputs.status", &format!("'{status}'"))
                    .replace("needs.admission.outputs.proof_phase", &format!("'{phase}'"))
                    .replace("github.event_name", &format!("'{event}'"))
                    .replace("github.event.label.name", &format!("'{label}'"));
                assert!(!expression.contains("needs.") && !expression.contains("github."));
                let output = fixture.run(
                    &format!("if [[ {expression} ]]; then exit 0; else exit 1; fi"),
                    &[],
                    None,
                )?;
                assert!(matches!(output.status.code(), Some(0 | 1)), "{output:?}");
                assert_eq!(
                    output.status.success(),
                    expected
                        && phase == "qualification"
                        // A step condition inside a guarded job carries no guard of its own.
                        && (repository == "EffortlessMetrics/ripr-swarm"
                            || !condition.contains("github.repository")),
                    "{condition}: {event}/{label}/{result}/{status}/{phase}/{repository}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn extension_queue_selection_uses_the_whole_group_not_the_last_pr_head() -> TestResult {
    let fixture = Fixture::new()?;
    let base = fixture.git(&["rev-parse", "HEAD"])?;
    fixture.git(&["checkout", "-b", "extension"])?;
    fixture.write("editors/vscode/src/extension.ts", "export {};\n")?;
    let extension = fixture.commit()?;
    fixture.git(&["checkout", "-b", "rust-only", &base])?;
    fixture.write("src/core.rs", "pub fn unchanged_extension() {}\n")?;
    let pr_head = fixture.commit()?;
    fixture.git(&["checkout", "-b", "queue", &base])?;
    fixture.git(&["cherry-pick", &extension])?;
    fixture.git(&["cherry-pick", &pr_head])?;
    let group = fixture.git(&["rev-parse", "HEAD"])?;
    assert_ne!(group, pr_head, "G combines both independent PRs");
    // The checkout and tip PR have no extension diff. Only B..G can see the
    // earlier constituent's extension change. PR behavior stays unchanged.
    fixture.git(&["checkout", "rust-only"])?;
    assert_eq!(vscode_select(&fixture, &base, &pr_head, "")?, "false");
    assert_eq!(
        vscode_select_subject(&fixture, "merge_group", &base, &pr_head, &base, &group, "")?,
        "true"
    );
    // A Rust-only group remains cheap even if an irrelevant PR identity names
    // an extension change. Scope comes exclusively from the queue event.
    assert_eq!(
        vscode_select_subject(
            &fixture,
            "merge_group",
            &base,
            &extension,
            &base,
            &pr_head,
            ""
        )?,
        "false"
    );
    for labels in ["vscode", "full-ci", "other,vscode,merge-ready"] {
        assert_eq!(
            vscode_select_subject(
                &fixture,
                "merge_group",
                &base,
                &pr_head,
                &base,
                &pr_head,
                labels
            )?,
            "true"
        );
    }
    Ok(())
}

#[test]
fn extension_queue_selection_does_not_fall_back_to_a_valid_pr_identity() -> TestResult {
    let fixture = Fixture::new()?;
    let base = fixture.git(&["rev-parse", "HEAD"])?;
    fixture.write("src/core.rs", "pub fn rust_only() {}\n")?;
    let head = fixture.commit()?;
    assert_eq!(vscode_select(&fixture, &base, &head, "")?, "false");
    for (group_base, group_head) in [
        ("", head.as_str()),
        (base.as_str(), ""),
        (base.as_str(), "malformed"),
        (base.as_str(), base.as_str()),
    ] {
        assert_eq!(
            vscode_select_subject(
                &fixture,
                "merge_group",
                &base,
                &head,
                group_base,
                group_head,
                ""
            )?,
            "true",
            "unknown/empty group must select, never reuse H's Rust-only diff"
        );
    }
    Ok(())
}

#[test]
fn extension_queue_event_bindings_and_test_checkout_are_explicit() -> TestResult {
    let selection = job("vscode-select")?;
    for binding in [
        "          EVENT_NAME: ${{ github.event_name }}",
        "          GROUP_BASE_SHA: ${{ github.event.merge_group.base_sha }}",
        "          GROUP_BASE_REF: ${{ github.event.merge_group.base_ref }}",
        "          GROUP_HEAD_SHA: ${{ github.event.merge_group.head_sha }}",
        "          HEAD_SHA: ${{ needs.admission.outputs.head }}",
        "          LABELS: ${{ needs.admission.outputs.labels }}",
    ] {
        assert_eq!(
            selection.lines().filter(|line| *line == binding).count(),
            1,
            "{binding}"
        );
    }
    assert!(job("vscode-e2e")?.contains("      ref: ${{ github.sha }}\n"));
    let reusable = include_str!("../../../../.github/workflows/vscode-e2e.yml");
    assert!(reusable.contains("          ref: ${{ inputs.ref || github.sha }}"));
    Ok(())
}

#[test]
fn extension_surface_selection_selects_the_surface_labels_and_every_doubt() -> TestResult {
    let fixture = Fixture::new()?;
    let base = fixture.git(&["rev-parse", "HEAD"])?;
    let with_change = |path: &str| -> TestResult<String> {
        fixture.git(&["checkout", "-q", "-B", "work", &base])?;
        fixture.write(path, "changed\n")?;
        fixture.commit()
    };
    let docs = with_change("docs/other.md")?;
    let ext = with_change("editors/vscode/src/extension.ts")?;
    let ci = with_change(".github/workflows/ci.yml")?;
    let e2e = with_change(".github/workflows/vscode-e2e.yml")?;
    let routed = with_change(".github/workflows/routed-rust.yml")?;
    // Unrelated change: not selected, so the e2e is skipped for this head.
    assert_eq!(
        vscode_select(&fixture, &base, &docs, "merge-ready")?,
        "false"
    );
    for head in [&ext, &ci, &e2e, &routed] {
        assert_eq!(vscode_select(&fixture, &base, head, "merge-ready")?, "true");
    }
    // Labels select regardless of the diff, and whole-label matching only.
    for labels in ["merge-ready,full-ci", "vscode,merge-ready", "full-ci"] {
        assert_eq!(vscode_select(&fixture, &base, &docs, labels)?, "true");
    }
    assert_eq!(
        vscode_select(
            &fixture,
            &base,
            &docs,
            "merge-ready,full-ci-extra,not-vscode"
        )?,
        "false"
    );
    // Every doubt selects: missing, malformed or unknown identities, an empty diff.
    assert_eq!(vscode_select(&fixture, "", &docs, "merge-ready")?, "true");
    assert_eq!(vscode_select(&fixture, &base, "", "merge-ready")?, "true");
    assert_eq!(
        vscode_select(&fixture, "nothex", &docs, "merge-ready")?,
        "true"
    );
    assert_eq!(
        vscode_select(&fixture, &base, &"0".repeat(40), "merge-ready")?,
        "true"
    );
    assert_eq!(
        vscode_select(&fixture, &base, &base, "merge-ready")?,
        "true"
    );
    Ok(())
}

#[test]
fn extension_surface_selection_sees_deletions_renames_odd_names_and_ambiguous_bases() -> TestResult
{
    let fixture = Fixture::new()?;
    fixture.write("editors/vscode/src/old.ts", "export {};\n")?;
    fixture.write("editors/vscode/odd\nname \"q\".ts", "export {};\n")?;
    let base = fixture.commit()?;
    // Deleting an extension file selects.
    fs::remove_file(fixture.root.join("editors/vscode/src/old.ts"))?;
    let deleted = fixture.commit()?;
    assert_eq!(
        vscode_select(&fixture, &base, &deleted, "merge-ready")?,
        "true"
    );
    // Renaming an extension file out of the tree selects; without
    // `--no-renames` only the new name outside the tree would be listed.
    fixture.git(&["checkout", "-q", "-B", "moved", &base])?;
    fs::create_dir_all(fixture.root.join("docs"))?;
    fs::rename(
        fixture.root.join("editors/vscode/src/old.ts"),
        fixture.root.join("docs/moved.ts"),
    )?;
    let moved = fixture.commit()?;
    assert_eq!(
        vscode_select(&fixture, &base, &moved, "merge-ready")?,
        "true"
    );
    // A newline-and-quote filename inside the tree stays intact and selects.
    fixture.git(&["checkout", "-q", "-B", "odd", &base])?;
    fs::write(
        fixture.root.join("editors/vscode/odd\nname \"q\".ts"),
        "export const changed = 1;\n",
    )?;
    let odd = fixture.commit()?;
    assert_eq!(vscode_select(&fixture, &base, &odd, "merge-ready")?, "true");
    // Lookalike paths outside the tree do not select.
    fixture.git(&["checkout", "-q", "-B", "look", &base])?;
    fixture.write("editors/vscode-notes/readme.md", "x\n")?;
    fixture.write("docs/editors/vscode/readme.md", "x\n")?;
    let look = fixture.commit()?;
    assert_eq!(
        vscode_select(&fixture, &base, &look, "merge-ready")?,
        "false"
    );
    // Criss-cross history has two merge bases; a three-dot diff could hide an
    // extension change, so the selection must not trust it.
    let tree = fixture.git(&["rev-parse", &format!("{base}^{{tree}}")])?;
    let left = fixture.git(&["commit-tree", &tree, "-p", &base, "-m", "left"])?;
    let right = fixture.git(&["commit-tree", &tree, "-p", &base, "-m", "right"])?;
    let ml = fixture.git(&["commit-tree", &tree, "-p", &left, "-p", &right, "-m", "ml"])?;
    let mr = fixture.git(&["commit-tree", &tree, "-p", &right, "-p", &left, "-m", "mr"])?;
    assert_eq!(
        fixture
            .git(&["merge-base", "--all", &ml, &mr])?
            .lines()
            .count(),
        2,
        "real criss-cross fixture"
    );
    assert_eq!(vscode_select(&fixture, &ml, &mr, "merge-ready")?, "true");
    // A merge-base lookup that errors also selects.
    let failing = fixture.wrapper("if [ \"$1\" = merge-base ]; then exit 2; fi")?;
    let output = fixture.run(
        &shell("vscode-select")?,
        &[
            ("BASE_SHA", &base),
            ("HEAD_SHA", &look),
            ("LABELS", "merge-ready"),
        ],
        Some(&failing),
    )?;
    assert!(output.status.success());
    let outputs = fs::read_to_string(fixture.root.join(".git/actions-output"))?;
    assert!(outputs.contains("selected=true"), "{outputs}");
    Ok(())
}

/// A docs-only queue entry compiles the whole `ripr` crate on a 16 GB runner,
/// so the job's swap goes in before its first build and nothing can skip it.
#[test]
fn docs_gate_adds_swap_before_its_first_build() -> TestResult {
    let gate = job("docs-gate")?;
    let marker = "      - name: Add swap headroom for the ripr test builds\n        run: |\n";
    assert_eq!(gate.matches(marker).count(), 1);
    let (before, _) = gate.split_once(marker).ok_or("swap step")?;
    for build in ["cargo policy", "cargo test", "cargo xtask"] {
        assert!(
            !before.contains(&format!("run: {build}"))
                && !before.contains(&format!("          {build}")),
            "`{build}` runs before the swap step"
        );
    }
    Ok(())
}
