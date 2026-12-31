#![cfg(not(ripr_lib_test_skip = "app"))]
// cfg(test) only: drive argv through the CLI adapter (tracked in #5193).
use crate::cli::commands::pr_evidence_command::parse_options;

#[test]
fn changed_files_digest_is_nul_framed_sorted_and_deduplicated() {
    let pair_a = changed_files_sha256(&["a\nb".to_string(), "c".to_string()]);
    let pair_b = changed_files_sha256(&["a".to_string(), "b\nc".to_string()]);
    assert_ne!(pair_a, pair_b, "embedded newline must not collide");
    let ab = changed_files_sha256(&["b".to_string(), "a".to_string(), "a".to_string()]);
    assert_eq!(
        ab,
        changed_files_sha256(&["a".to_string(), "b".to_string()])
    );
    let omitted = changed_files_sha256(&["a".to_string()]);
    assert_ne!(ab, omitted, "omission changes the digest");
    assert!(valid_sha256_digest(&ab));
}

#[test]
fn changed_files_digest_matches_shared_corpus() -> Result<(), String> {
    // Both PR-evidence producers carry their own copy of the digest
    // helper; this corpus (digests computed independently with Python
    // hashlib) is the shared oracle that keeps them in agreement.
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("tests/fixtures/verification/ripr/changed-files-digest.corpus.json");
    let text =
        fs::read_to_string(&path).map_err(|err| format!("read {}: {err}", path.display()))?;
    let corpus: Value =
        serde_json::from_str(&text).map_err(|err| format!("parse {}: {err}", path.display()))?;
    let cases = corpus["cases"].as_array().ok_or("corpus has no cases")?;
    if cases.len() < 8 {
        return Err(format!("corpus shrank to {} cases", cases.len()));
    }
    for case in cases {
        let name = case["name"].as_str().ok_or("case without name")?;
        let paths = case["paths"]
            .as_array()
            .ok_or("case without paths")?
            .iter()
            .map(|p| p.as_str().map(str::to_string).ok_or("non-string path"))
            .collect::<Result<Vec<_>, _>>()?;
        let want = case["sha256"].as_str().ok_or("case without sha256")?;
        let got = changed_files_sha256(&paths);
        if got != want {
            return Err(format!("{name}: digest {got}, corpus expects {want}"));
        }
    }
    Ok(())
}

#[test]
fn packets_carry_digest_and_validator_rejects_malformed_digest() {
    let changed = vec!["src/lib.rs".to_string()];
    let check =
        json!({"summary": {"weakly_exposed": 0, "reachable_unrevealed": 0, "no_static_path": 0}});
    for mut packet in [
        pr_evidence_packet(&options(), &changed, &check),
        pr_evidence_error_packet(&options(), &changed, "boom"),
    ] {
        assert_eq!(
            packet["summary"]["changed_files_sha256"],
            changed_files_sha256(&changed)
        );
        assert!(packet["summary"]["changed_files_recipe"].is_string());
        let ok = validate_packet_value(&packet, &options(), 1, true);
        assert!(!ok.iter().any(|v| v.contains("changed_files_")), "{ok:?}");
        packet["summary"]["changed_files_sha256"] = json!("sha256:xyz");
        packet["summary"]["changed_files_recipe"] = json!("");
        let bad = validate_packet_value(&packet, &options(), 1, true);
        assert!(bad.iter().any(|v| v.contains("changed_files_sha256")));
        assert!(bad.iter().any(|v| v.contains("changed_files_recipe")));
    }
}
use super::*;

fn options() -> PrEvidenceOptions {
    PrEvidenceOptions {
        root: ".".to_string(),
        root_explicit: false,
        base: "origin/main".to_string(),
        base_explicit: true,
        head: "HEAD".to_string(),
        check: false,
        canonical_delta: false,
    }
}

#[test]
fn run_git_output_bytes_forwards_its_deadline_to_git() -> Result<(), String> {
    // #4363: a zero deadline is refused before spawn with the named
    // timeout error. Dropping the deadline would instead report the
    // missing root as a spawn failure, which this rejects.
    let missing = std::env::temp_dir().join(format!(
        "ripr-pr-evidence-deadline-missing-{}",
        std::process::id()
    ));
    let bounded =
        run_git_output_bytes_within(&missing, &["rev-parse", "HEAD"], Duration::from_mins(1));
    match bounded {
        // #15257: the spawn failure keeps the argv and the cause, names a
        // retry step, and never suggests `--diff`, which this command
        // does not take.
        Err(err)
            if !err.contains(crate::git::GIT_INVOCATION_TIMEOUT_PREFIX)
                && err.starts_with("failed to run git rev-parse HEAD: ")
                && err.ends_with("; fix the git failure, then rerun the command")
                && !err.contains("--diff") => {}
        other => return Err(format!("control: expected a spawn failure, got {other:?}")),
    }
    match run_git_output_bytes_within(&missing, &["rev-parse", "HEAD"], Duration::ZERO) {
        Err(err) if err.contains(crate::git::GIT_INVOCATION_TIMEOUT_PREFIX) => Ok(()),
        other => Err(format!("zero deadline must be refused, got {other:?}")),
    }
}

/// Issue #3930: the PR-evidence diff rides the same pinned Git
/// presentation as the analysis loaders. On an ordinary repository the
/// packet diff must be byte-identical to the pre-repair argv output;
/// non-UTF-8 git output must fail with a named error rather than
/// record replacement characters (the pre-#3930 contract); and a
/// textconv driver that hides source must not reach the packet
/// artifact: the pre-repair argv is the control (an empty patch proves
/// the fixture hides the edit), and `write_diff` must retain the
/// source edit.
#[test]
fn write_diff_ignores_textconv_like_analysis_loaders() -> Result<(), String> {
    use crate::testing::fixture_git::{fixture_git_ok, remove_fixture_tree};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    /// Scoped cleanup: the unique temporary repository is removed on
    /// every exit, including early `?` returns and panics (Windows
    /// readonly Git objects included).
    struct FixtureGuard<'a> {
        repo: &'a Path,
    }
    impl Drop for FixtureGuard<'_> {
        fn drop(&mut self) {
            let _ = remove_fixture_tree(self.repo);
        }
    }

    static NEXT: AtomicU64 = AtomicU64::new(0);
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| format!("system time before unix epoch: {error}"))?
        .as_nanos();
    let repo = std::env::temp_dir().join(format!(
        "ripr-pr-evidence-textconv-{}-{stamp}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _guard = FixtureGuard { repo: &repo };
    fs::create_dir_all(repo.join("src"))
        .map_err(|error| format!("create fixture src failed: {error}"))?;
    fixture_git_ok(&repo, &["init", "--initial-branch=main"])?;
    for (key, value) in [
        ("user.name", "PR Evidence"),
        ("user.email", "pr-evidence@example.com"),
        ("commit.gpgsign", "false"),
        ("core.autocrlf", "false"),
    ] {
        fixture_git_ok(&repo, &["config", "--local", key, value])?;
    }
    fs::write(repo.join(".gitattributes"), "src/lib.rs diff=audit\n")
        .map_err(|error| format!("write gitattributes failed: {error}"))?;
    // Seven lines with the edit on line 4: three context lines exist
    // on each side, so `--unified=0` and `--unified=3` produce
    // different bytes and the byte-identity pin below discriminates
    // the evidence-path context selection.
    fs::write(
        repo.join("src/lib.rs"),
        "pub const A: u32 = 1;\n\
             pub const B: u32 = 2;\n\
             pub const C: u32 = 3;\n\
             pub const VALUE: u32 = 1;\n\
             pub const D: u32 = 4;\n\
             pub const E: u32 = 5;\n\
             pub const F: u32 = 6;\n",
    )
    .map_err(|error| format!("write base source failed: {error}"))?;
    fixture_git_ok(&repo, &["add", "."])?;
    fixture_git_ok(&repo, &["commit", "--quiet", "-m", "base"])?;
    fixture_git_ok(&repo, &["tag", "evidence-base"])?;
    fs::write(
        repo.join("src/lib.rs"),
        "pub const A: u32 = 1;\n\
             pub const B: u32 = 2;\n\
             pub const C: u32 = 3;\n\
             pub const VALUE: u32 = 2;\n\
             pub const D: u32 = 4;\n\
             pub const E: u32 = 5;\n\
             pub const F: u32 = 6;\n",
    )
    .map_err(|error| format!("write edited source failed: {error}"))?;
    fixture_git_ok(&repo, &["add", "src/lib.rs"])?;
    fixture_git_ok(&repo, &["commit", "--quiet", "-m", "edit"])?;
    let range = "evidence-base...HEAD";
    let options = PrEvidenceOptions {
        root: ".".to_string(),
        root_explicit: false,
        base: "evidence-base".to_string(),
        base_explicit: true,
        head: "HEAD".to_string(),
        check: false,
        canonical_delta: false,
    };
    // Byte-compatibility: with no ambient diff configuration yet, the
    // routed packet diff must be byte-identical to the pre-repair argv
    // output (three context lines, the pre-#3930 presentation). The
    // baseline states context and color explicitly so ambient
    // `diff.context` / color configuration cannot move it while the
    // packet command stays pinned; on ordinary repositories this is
    // exactly what the pre-repair argv emitted, except that `index`
    // lines carry full blob ids since #15954 (`--full-index`), so the
    // recorded bytes no longer depend on `core.abbrev` or clone size.
    let baseline = &[
        "diff",
        "--binary",
        "--full-index",
        "--no-ext-diff",
        "--unified=3",
        "--no-color",
        range,
    ];
    let raw = run_git_output(&repo, baseline)?;
    write_diff(&repo, &options)?;
    let pinned = fs::read(repo.join(PR_DIFF))
        .map_err(|error| format!("read packet diff failed: {error}"))?;
    assert_eq!(
        pinned,
        raw.as_bytes(),
        "packet diff must stay byte-identical to the pre-repair argv on ordinary repositories"
    );
    // Strictness: a tracked text file with non-UTF-8 bytes must fail
    // the packet diff with a named error (the pre-#3930 contract),
    // never record replacement characters. No textconv driver is
    // configured yet, so the raw bytes reach the decode. The edit is
    // restored afterwards for the textconv phases below.
    fs::write(
        repo.join("src/lib.rs"),
        b"pub const VALUE: u32 = 1;\nlatin1: \xe9\n",
    )
    .map_err(|error| format!("write non-UTF-8 source failed: {error}"))?;
    fixture_git_ok(&repo, &["add", "src/lib.rs"])?;
    fixture_git_ok(&repo, &["commit", "--quiet", "-m", "non-utf8"])?;
    match write_diff(&repo, &options) {
        Ok(()) => {
            return Err("packet diff must reject non-UTF-8 git output".to_string());
        }
        Err(err) => assert!(
            err.contains("UTF-8"),
            "unexpected strict-decode error: {err}"
        ),
    }
    fs::write(
        repo.join("src/lib.rs"),
        "pub const A: u32 = 1;\n\
             pub const B: u32 = 2;\n\
             pub const C: u32 = 3;\n\
             pub const VALUE: u32 = 2;\n\
             pub const D: u32 = 4;\n\
             pub const E: u32 = 5;\n\
             pub const F: u32 = 6;\n",
    )
    .map_err(|error| format!("restore edited source failed: {error}"))?;
    fixture_git_ok(&repo, &["add", "src/lib.rs"])?;
    fixture_git_ok(&repo, &["commit", "--quiet", "-m", "restore"])?;
    // Git itself is the constant-output helper on Unix and
    // Windows; no shell script, executable permission, or global
    // environment mutation.
    fixture_git_ok(
        &repo,
        &["config", "--local", "diff.audit.textconv", "git --version"],
    )?;
    // Control: the pre-repair argv lets the textconv hide the source
    // edit. Without this control a broken fixture could let the
    // regression pass. Same isolated baseline as above; the textconv
    // driver still comes from the fixture-local configuration, so the
    // control keeps its meaning under ambient git configuration. The
    // wrapper turns text conversion off, so the control asks for it.
    let raw = run_git_output(
        &repo,
        &[
            "diff",
            "--binary",
            "--full-index",
            "--no-ext-diff",
            "--textconv",
            "--unified=3",
            "--no-color",
            range,
        ],
    )?;
    assert!(
        raw.trim().is_empty(),
        "the constant textconv must hide the source edit"
    );
    write_diff(&repo, &options)?;
    let diff = fs::read_to_string(repo.join(PR_DIFF))
        .map_err(|error| format!("read packet diff failed: {error}"))?;
    assert!(
        diff.contains("pub const VALUE"),
        "packet diff must retain the source edit despite textconv"
    );
    assert!(
        diff.contains("pub const C: u32 = 3;") && diff.contains("pub const D: u32 = 4;"),
        "packet diff must keep the three-line presentation around the edit"
    );
    assert!(
        !diff.contains('\u{1b}'),
        "packet diff must not contain color"
    );
    Ok(())
}

#[test]
fn parse_defaults_and_check_mode() -> Result<(), String> {
    assert_eq!(
        parse_options(&[])?,
        PrEvidenceOptions {
            base_explicit: false,
            ..options()
        }
    );
    let parsed = parse_options(&["--base".into(), "main".into(), "--check".into()])?;
    assert_eq!(parsed.base, "main");
    assert!(parsed.base_explicit);
    assert!(parsed.check);
    Ok(())
}

#[test]
fn parse_rejects_unknown_or_empty_args() -> Result<(), String> {
    match parse_options(&["--bad".into()]) {
        Err(msg) if msg.contains("--bad") => Ok(()),
        other => Err(format!("expected unknown-arg error, got {other:?}")),
    }?;
    match parse_options(&["--base".into(), "".into()]) {
        Err(msg) if msg.contains("non-empty") => Ok(()),
        other => Err(format!("expected non-empty error, got {other:?}")),
    }
}

#[test]
fn packet_maps_check_summary_to_routing_fields() {
    let check = json!({
        "summary": {
            "weakly_exposed": 2,
            "reachable_unrevealed": 1,
            "no_static_path": 0
        },
        "findings": [
            {
                "classification": "weakly_exposed",
                "source_currentness": "candidate_current",
                "probe": {
                    "family": "predicate",
                    "file": "src/lib.rs",
                    "line": 8,
                    "expression": "amount >= threshold"
                }
            },
            {
                "classification": "weakly_exposed",
                "source_currentness": "candidate_current",
                "probe": {
                    "family": "predicate",
                    "file": "src/other.rs",
                    "line": 3,
                    "expression": "other >= bound"
                }
            },
            {
                "classification": "reachable_unrevealed",
                "source_currentness": "candidate_current",
                "probe": {
                    "family": "side_effect",
                    "file": "src/lib.rs",
                    "line": 12,
                    "expression": "publish(event)"
                }
            }
        ]
    });
    let changed = vec!["src/lib.rs".to_string(), "tests/lib.rs".to_string()];
    let packet = pr_evidence_packet(&options(), &changed, &check);
    assert_eq!(packet["summary"]["changed_files"], 2);
    assert_eq!(packet["summary"]["weakly_exposed"], 2);
    assert_eq!(packet["summary"]["reachable_unrevealed"], 1);
    assert_eq!(packet["summary"]["severe_gaps"], 3);
    assert_eq!(packet["summary"]["requires_targeted_mutation"], true);
    assert_eq!(packet["summary"]["routing_reason"], "ripr severe gap");
    assert_eq!(
        packet["summary"]["targeted_mutation_route"]["status"],
        "candidate"
    );
    assert_eq!(
        packet["summary"]["targeted_mutation_route"]["candidates"][0]["from"],
        ">="
    );
    assert_eq!(
        packet["summary"]["targeted_mutation_route"]["candidates"][0]["to"],
        ">"
    );
}

#[test]
fn packet_names_limitation_when_severe_finding_has_no_safe_candidate() {
    let packet = pr_evidence_packet(
        &options(),
        &["src/lib.rs".to_string()],
        &json!({
            "summary": {"weakly_exposed": 1, "reachable_unrevealed": 0, "no_static_path": 0},
            "findings": [{
                "classification": "weakly_exposed",
                "source_currentness": "candidate_current",
                "probe": {"family": "call_presence", "file": "src/lib.rs", "line": 8, "expression": "publish(event)"}
            }]
        }),
    );
    assert_eq!(
        packet["summary"]["targeted_mutation_route"]["status"],
        "static_limitation"
    );
    assert_eq!(
        packet["summary"]["targeted_mutation_route"]["candidates"]
            .as_array()
            .map(Vec::len),
        Some(0)
    );
    assert_eq!(
        packet["summary"]["targeted_mutation_route"]["limitations"][0]["kind"],
        "no_safe_candidate"
    );
    assert!(validate_packet_value(&packet, &options(), 1, true).is_empty());
}

#[test]
fn targeted_mutation_route_covers_operator_variants_and_fail_closed_inputs() {
    let mut findings = vec![
        (">=", ">"),
        ("<=", "<"),
        ("==", "!="),
        ("!=", "=="),
        (">", ">="),
        ("<", "<=")
    ]
    .into_iter()
    .map(|(operator, _)| {
        json!({
            "classification": "weakly_exposed",
            "source_currentness": "candidate_current",
            "probe": {"family": "predicate", "file": "src/lib.rs", "line": 8, "expression": format!("value {operator} limit")}
        })
    })
    .collect::<Vec<_>>();
    findings.push(json!({
        "classification": "weakly_exposed",
        "source_currentness": "candidate_current",
        "probe": {"family": "predicate", "file": "src/lib.rs", "line": 8, "expression": "value >= limit"}
    }));
    findings.push(json!({
        "classification": "weakly_exposed",
        "source_currentness": "candidate_current",
        "probe": {"family": "call_presence", "file": "src/lib.rs", "line": 9, "expression": "publish(value)"}
    }));
    findings.push(
        json!({"classification": "weakly_exposed", "source_currentness": "candidate_current"}),
    );
    findings.push(json!({
        "classification": "weakly_exposed",
        "source_currentness": "candidate_current",
        "probe": {"family": "predicate", "line": 10, "expression": "value >= limit"}
    }));
    findings.push(json!({
        "classification": "weakly_exposed",
        "source_currentness": "candidate_current",
        "probe": {"family": "predicate", "file": "src/lib.rs", "expression": "value >= limit"}
    }));
    findings.push(json!({
        "classification": "weakly_exposed",
        "source_currentness": "candidate_current",
        "probe": {"family": "predicate", "file": "src/lib.rs", "line": 11, "expression": "value + limit"}
    }));
    let route = targeted_mutation_route(&json!({"findings": findings}), true);
    assert_eq!(route["status"], "candidate");
    assert_eq!(route["candidates"].as_array().map(Vec::len), Some(6));
    assert_eq!(route["limitations"].as_array().map(Vec::len), Some(5));
}

#[test]
fn markdown_renders_targeted_mutation_candidate_and_limitation() {
    let packet = pr_evidence_packet(
        &options(),
        &["src/lib.rs".to_string()],
        &json!({
            "summary": {"weakly_exposed": 1, "reachable_unrevealed": 0, "no_static_path": 0},
            "findings": [
                {"classification": "weakly_exposed", "source_currentness": "candidate_current", "probe": {"family": "predicate", "file": "src/lib.rs", "line": 8, "expression": "value >= limit"}},
                {"classification": "weakly_exposed", "source_currentness": "candidate_current", "probe": {"family": "call_presence", "file": "src/lib.rs", "line": 9, "expression": "publish(value)"}}
            ]
        }),
    );
    let markdown = render_pr_evidence_markdown(&packet);
    assert!(markdown.contains("route: `candidate`"));
    assert!(markdown.contains("cargo mutants --file"));
    assert!(markdown.contains("no safe concrete mutation candidate"));
}

#[test]
fn packet_without_check_summary_is_incomplete_and_warns() {
    let packet = pr_evidence_packet(&options(), &[], &json!({}));
    assert_eq!(packet["status"], "incomplete");
    assert_eq!(packet["warnings"][0]["kind"], "invalid_json");
    assert_eq!(
        packet["summary"]["targeted_mutation_route"]["status"],
        "not_required"
    );
}

#[test]
fn pr_config_preserves_the_loaded_identity_without_starting_an_exporter() -> Result<(), String> {
    let root = temp_repo("ripr-pr-language-config")?;
    let text = "[analysis]\nmode = \"deep\"\n[perl]\nproducer = \"perl-lsp\"\n";
    write_repo_file(&root, "ripr.toml", text)?;
    let loaded = crate::config::load_for_root(&root)?;
    let projected = pr_check_config(&root)?;
    fs::remove_dir_all(&root).map_err(|err| err.to_string())?;
    assert_eq!(loaded.active_perl_producer(), Some("perl-lsp"));
    assert_eq!(projected.active_perl_producer(), None);
    assert_eq!(projected.analysis(), RiprConfig::default().analysis());
    assert_eq!(
        crate::config::loaded_config_identity(&projected),
        Some(crate::config::config_text_identity(text))
    );
    Ok(())
}

#[test]
fn missing_language_coverage_cannot_claim_complete_evidence() {
    let warning = coverage_warning(None);
    let packet = scoped_pr_evidence_packet(
        &options(),
        &["src/lib.rs".to_string()],
        Some(&json!({"summary": {}, "findings": []})),
        warning.as_deref(),
        &[],
        true,
    );
    assert_eq!(packet["status"], "incomplete");
    assert_eq!(packet["summary"]["routing_reason"], "analysis incomplete");
    assert_eq!(packet["summary"]["severe_gaps"], 0);
}

#[test]
fn error_packet_is_contract_valid_and_actionable() {
    let changed = vec!["src/lib.rs".to_string()];
    let packet = pr_evidence_error_packet(
        &options(),
        &changed,
        "ripr check for PR evidence failed; retry command: ripr pr-evidence --base origin/main --head HEAD --root .",
    );
    assert_eq!(packet["status"], "error");
    assert_eq!(packet["summary"]["changed_files"], 1);
    assert_eq!(packet["summary"]["severe_gaps"], 0);
    assert_eq!(packet["summary"]["ripr_severe_gap"], false);
    assert_eq!(packet["warnings"][0]["kind"], "tool_error");
    assert!(
        packet["warnings"][0]["message"]
            .as_str()
            .unwrap_or_default()
            .contains("retry command")
    );
    let violations = validate_packet_value(&packet, &options(), 1, true);
    assert_eq!(violations, Vec::<String>::new());
}

#[test]
fn validation_rejects_changed_file_drift() {
    let packet = pr_evidence_packet(
        &options(),
        &["src/lib.rs".to_string()],
        &json!({
            "summary": {
                "weakly_exposed": 0,
                "reachable_unrevealed": 0,
                "no_static_path": 0
            }
        }),
    );
    let violations = validate_packet_value(&packet, &options(), 2, true);
    assert!(
        violations
            .iter()
            .any(|violation| { violation.contains("summary.changed_files is 1, expected 2") })
    );
}

#[test]
fn validation_requires_markdown_artifact() {
    let packet = pr_evidence_packet(
        &options(),
        &[],
        &json!({
            "summary": {
                "weakly_exposed": 0,
                "reachable_unrevealed": 0,
                "no_static_path": 0
            }
        }),
    );
    let violations = validate_packet_value(&packet, &options(), 0, false);
    assert!(violations.contains(&format!("{PR_EVIDENCE_MD} is missing")));
}

#[test]
fn markdown_renders_stable_summary_sections() {
    let packet = pr_evidence_packet(
        &options(),
        &["src/lib.rs".to_string()],
        &json!({
            "summary": {
                "weakly_exposed": 1,
                "reachable_unrevealed": 0,
                "no_static_path": 0
            }
        }),
    );
    let markdown = render_pr_evidence_markdown(&packet);
    assert!(markdown.contains("# PR Evidence Summary"));
    assert!(markdown.contains("## Fast Gate"));
    assert!(markdown.contains("## RIPR"));
    assert!(markdown.contains("## Targeted Mutation"));
    assert!(markdown.contains("target/ripr/pr/repo-exposure.json"));
}

#[test]
fn markdown_renders_error_warnings() {
    let packet = pr_evidence_error_packet(
        &options(),
        &["src/lib.rs".to_string()],
        "ripr check for PR evidence failed; retry command: ripr pr-evidence --base origin/main --head HEAD --root .",
    );
    let markdown = render_pr_evidence_markdown(&packet);
    assert!(markdown.contains("## Warnings"));
    assert!(markdown.contains("tool_error"));
    assert!(markdown.contains("retry command"));
}

#[test]
fn write_pr_evidence_writes_error_packet_when_check_fails() -> Result<(), String> {
    let repo = temp_repo("ripr-pr-evidence-error-packet")?;
    run_git(&repo, &["init"])?;
    run_git(&repo, &["config", "user.email", "ripr-pr@example.invalid"])?;
    run_git(&repo, &["config", "user.name", "RIPR PR Test"])?;
    write_repo_file(&repo, "README.md", "# sample\n")?;
    run_git(&repo, &["add", "."])?;
    run_git(&repo, &["commit", "--no-gpg-sign", "-m", "initial"])?;
    write_repo_file(&repo, "src/lib.rs", "pub fn value() -> u8 { 1 }\n")?;
    run_git(&repo, &["add", "."])?;
    run_git(&repo, &["commit", "--no-gpg-sign", "-m", "add rust"])?;

    let options = PrEvidenceOptions {
        base: "HEAD~1".to_string(),
        head: "HEAD".to_string(),
        ..options()
    };
    let generation_error = match write_pr_evidence_with_runner(
        &repo,
        &options,
        |_repo, _options, _config| {
            Err("ripr check for PR evidence failed; retry command: ripr pr-evidence --base HEAD~1 --head HEAD --root .".to_string())
        },
    ) {
        Ok(()) => return Err("producer failure did not fail closed".to_string()),
        Err(error) => error,
    };
    assert!(generation_error.contains("producer failed"));

    let check_error = match check_pr_evidence(&repo, &options) {
        Ok(()) => return Err("standalone check accepted preserved error packet".to_string()),
        Err(error) => error,
    };
    assert!(check_error.contains("producer failed"));

    let packet_text = fs::read_to_string(repo.join(PR_EVIDENCE_JSON))
        .map_err(|err| format!("read packet: {err}"))?;
    let packet: Value =
        serde_json::from_str(&packet_text).map_err(|err| format!("parse packet: {err}"))?;
    assert_eq!(packet["status"], "error");
    assert_eq!(packet["warnings"][0]["kind"], "tool_error");
    assert!(repo.join(PR_DIFF).exists());
    assert!(repo.join(PR_EVIDENCE_MD).exists());

    // A successful check with unreadable JSON takes the conversion error
    // path. Its recovery advice must survive the one-line packet warning.
    let Err(conversion) = write_pr_evidence_with_runner(&repo, &options, |_, _, _| {
        Ok(PrCheck {
            json: "not JSON".to_string(),
            coverage_warning: None,
        })
    }) else {
        return Err("invalid check output did not fail closed".to_string());
    };
    assert!(conversion.contains("not valid JSON"), "{conversion}");
    assert!(conversion.contains("ripr pr-evidence"), "{conversion}");
    assert!(
        conversion.contains("ripr diff --format json"),
        "{conversion}"
    );
    assert!(conversion.contains("--root ."), "{conversion}");
    assert!(conversion.contains("--base") && conversion.contains("--head"));
    assert_eq!(check_pr_evidence(&repo, &options), Err(conversion));

    fs::remove_dir_all(&repo).map_err(|err| format!("cleanup {}: {err}", repo.display()))?;
    Ok(())
}

/// A rerun replaces each packet file instead of rewriting it in place: a
/// reader still holding the previous file (modelled by a hard link taken
/// between two runs) keeps the complete previous bytes while the published
/// path carries the complete new ones. An in-place truncate-and-write
/// changes the held bytes too, and is what leaves a truncated packet
/// behind when a run is interrupted.
#[test]
fn rerun_replaces_packet_files_without_rewriting_them_in_place() -> Result<(), String> {
    let repo = temp_repo("ripr-pr-evidence-atomic-rerun")?;
    run_git(&repo, &["init"])?;
    run_git(&repo, &["config", "user.email", "ripr-pr@example.invalid"])?;
    run_git(&repo, &["config", "user.name", "RIPR PR Test"])?;
    write_repo_file(&repo, "README.md", "# sample\n")?;
    run_git(&repo, &["add", "."])?;
    run_git(&repo, &["commit", "--no-gpg-sign", "-m", "initial"])?;
    write_repo_file(&repo, "src/lib.rs", "pub fn value() -> u8 { 1 }\n")?;
    run_git(&repo, &["add", "."])?;
    run_git(&repo, &["commit", "--no-gpg-sign", "-m", "add rust"])?;
    let options = PrEvidenceOptions {
        base: "HEAD~1".to_string(),
        head: "HEAD".to_string(),
        ..options()
    };
    let run = |error: &'static str| -> Result<(), String> {
        match write_pr_evidence_with_runner(&repo, &options, |_repo, _options, _config| {
            Err(error.to_string())
        }) {
            Ok(()) => Err("producer failure did not fail closed".to_string()),
            Err(_) => Ok(()),
        }
    };
    let read = |path: &Path| -> Result<String, String> {
        fs::read_to_string(path).map_err(|err| format!("read {}: {err}", path.display()))
    };

    run("first run marker")?;
    let outputs = [PR_EVIDENCE_JSON, PR_EVIDENCE_MD, PR_DIFF];
    let mut held = Vec::new();
    for output in outputs {
        let published = repo.join(output);
        let link = repo.join(format!("{output}.held"));
        fs::hard_link(&published, &link).map_err(|err| format!("hold {output}: {err}"))?;
        held.push((output, published.clone(), link, read(&published)?));
    }
    assert!(held[0].3.contains("first run marker"), "{}", held[0].3);
    assert!(held[1].3.contains("first run marker"), "{}", held[1].3);

    assert!(held[2].3.contains("value() -> u8 { 1 }"), "{}", held[2].3);

    // Move HEAD so the second run's diff differs from the first: an
    // in-place rewrite of the diff then changes the held bytes too.
    write_repo_file(&repo, "src/lib.rs", "pub fn value() -> u8 { 2 }\n")?;
    run_git(&repo, &["add", "."])?;
    run_git(&repo, &["commit", "--no-gpg-sign", "-m", "change rust"])?;

    run("second run marker")?;
    for (output, published, link, first_bytes) in &held {
        // The held file is the previous complete output, untouched.
        assert_eq!(&read(link)?, first_bytes, "{output} was rewritten in place");
        // The published path carries a complete new output.
        let second = read(published)?;
        if *output != PR_DIFF {
            assert!(second.contains("second run marker"), "{output}: {second}");
            assert!(!second.contains("first run marker"), "{output}: {second}");
        } else {
            assert!(second.contains("value() -> u8 { 2 }"), "{output}: {second}");
            assert_ne!(
                &second, first_bytes,
                "{output} diff did not change between runs"
            );
        }
    }
    let packet: Value = serde_json::from_str(&read(&repo.join(PR_EVIDENCE_JSON))?)
        .map_err(|err| format!("parse packet: {err}"))?;
    assert_eq!(packet["status"], "error");
    // No temporary file is left next to the outputs.
    let dir = repo
        .join(PR_EVIDENCE_JSON)
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| "packet has no parent".to_string())?;
    let mut names = fs::read_dir(&dir)
        .map_err(|err| format!("list {}: {err}", dir.display()))?
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    names.sort();
    let mut expected = outputs
        .iter()
        .flat_map(|output| {
            let name = Path::new(output)
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            [name.clone(), format!("{name}.held")]
        })
        .collect::<Vec<_>>();
    expected.sort();
    assert_eq!(names, expected);

    fs::remove_dir_all(&repo).map_err(|err| format!("cleanup {}: {err}", repo.display()))?;
    Ok(())
}

/// #17514: the diff's directory is judged, not the file. The write replaces a
/// link at the file's own name, so the linked file keeps its text.
#[cfg(unix)]
#[test]
fn a_linked_diff_file_is_replaced_and_its_target_is_kept() -> Result<(), String> {
    let repo = temp_repo("ripr-pr-evidence-linked-diff")?;
    run_git(&repo, &["init"])?;
    run_git(&repo, &["config", "user.email", "ripr-pr@example.invalid"])?;
    run_git(&repo, &["config", "user.name", "RIPR PR Test"])?;
    write_repo_file(&repo, "README.md", "# sample\n")?;
    run_git(&repo, &["add", "."])?;
    run_git(&repo, &["commit", "--no-gpg-sign", "-m", "initial"])?;
    write_repo_file(&repo, "src/lib.rs", "pub fn value() -> u8 { 1 }\n")?;
    run_git(&repo, &["add", "."])?;
    run_git(&repo, &["commit", "--no-gpg-sign", "-m", "add rust"])?;
    let outside = repo.with_extension("outside.diff");
    fs::write(&outside, "keep\n").map_err(|err| format!("write target: {err}"))?;
    let diff = repo.join(PR_DIFF);
    fs::create_dir_all(diff.parent().ok_or("no parent")?)
        .map_err(|err| format!("create diff directory: {err}"))?;
    std::os::unix::fs::symlink(&outside, &diff).map_err(|err| format!("link: {err}"))?;

    let options = PrEvidenceOptions {
        base: "HEAD~1".to_string(),
        head: "HEAD".to_string(),
        ..options()
    };
    // The runner is reached only once the diff is written.
    let result = write_pr_evidence_with_runner(&repo, &options, |_repo, _options, _config| {
        Err("runner reached".to_string())
    });
    match result {
        Err(error) if error.contains("runner reached") => {}
        other => return Err(format!("expected the runner's error, got {other:?}")),
    }
    let metadata = fs::symlink_metadata(&diff).map_err(|err| format!("stat diff: {err}"))?;
    assert!(metadata.is_file(), "the link was not replaced");
    let written = fs::read_to_string(&diff).map_err(|err| format!("read diff: {err}"))?;
    assert!(written.contains("value() -> u8 { 1 }"), "{written}");
    let kept = fs::read_to_string(&outside).map_err(|err| format!("read target: {err}"))?;
    assert_eq!(kept, "keep\n");

    fs::remove_file(&outside).map_err(|err| format!("cleanup: {err}"))?;
    fs::remove_dir_all(&repo).map_err(|err| format!("cleanup {}: {err}", repo.display()))
}

#[test]
fn write_and_check_packet_in_git_repo() -> Result<(), String> {
    let repo = temp_repo("ripr-pr-evidence-packet")?;
    run_git(&repo, &["init"])?;
    run_git(&repo, &["config", "user.email", "ripr-pr@example.invalid"])?;
    run_git(&repo, &["config", "user.name", "RIPR PR Test"])?;
    write_repo_file(&repo, "README.md", "# sample\n")?;
    run_git(&repo, &["add", "."])?;
    run_git(&repo, &["commit", "--no-gpg-sign", "-m", "initial"])?;
    write_repo_file(&repo, "src/lib.rs", "pub fn value() -> u8 { 1 }\n")?;
    run_git(&repo, &["add", "."])?;
    run_git(&repo, &["commit", "--no-gpg-sign", "-m", "add rust"])?;

    let options = PrEvidenceOptions {
        base: "HEAD~1".to_string(),
        head: "HEAD".to_string(),
        ..options()
    };
    let check_json = r#"{
          "summary": {
            "weakly_exposed": 1,
            "reachable_unrevealed": 0,
            "no_static_path": 0
          }
        }"#;
    write_pr_evidence_from_check_json(&repo, &options, check_json)?;
    check_pr_evidence(&repo, &options)?;

    let packet_text = fs::read_to_string(repo.join(PR_EVIDENCE_JSON))
        .map_err(|err| format!("read packet: {err}"))?;
    let packet: Value =
        serde_json::from_str(&packet_text).map_err(|err| format!("parse packet: {err}"))?;
    assert_eq!(packet["summary"]["changed_files"], 1);
    assert_eq!(packet["summary"]["weakly_exposed"], 1);
    assert_eq!(packet["summary"]["requires_targeted_mutation"], true);
    assert!(repo.join(PR_DIFF).exists());
    assert!(repo.join(PR_EVIDENCE_MD).exists());

    fs::remove_dir_all(&repo).map_err(|err| format!("cleanup {}: {err}", repo.display()))?;
    Ok(())
}

#[test]
fn command_root_path_resolves_relative_to_repo() {
    let repo = Path::new("/repo");
    assert_eq!(command_root_path(repo, "."), Path::new("/repo/."));
    assert_eq!(command_root_path(repo, "/abs/root"), Path::new("/abs/root"));
}

fn temp_repo(name: &str) -> Result<PathBuf, String> {
    let unique = format!(
        "{}-{}-{}",
        name,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|err| format!("system clock before epoch: {err}"))?
            .as_nanos()
    );
    let path = std::env::temp_dir().join(unique);
    fs::create_dir_all(&path).map_err(|err| format!("create {}: {err}", path.display()))?;
    Ok(path)
}

fn write_repo_file(repo: &Path, relative: &str, text: &str) -> Result<(), String> {
    let path = repo.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| format!("create {}: {err}", parent.display()))?;
    }
    fs::write(&path, text).map_err(|err| format!("write {}: {err}", path.display()))
}

fn run_git(repo: &Path, args: &[&str]) -> Result<(), String> {
    run_git_output(repo, args).map(|_| ())
}

#[test]
fn strict_changed_file_inventory_rejects_non_utf8() -> Result<(), String> {
    // The strict-failure side of the NUL authority at the product
    // pr-evidence decode boundary: non-UTF-8 records fail loudly
    // instead of collapsing through lossy conversion.
    let err = match decode_changed_files(b"ok.txt\0\xffbad\0") {
        Err(err) => err,
        Ok(files) => {
            return Err(format!("non-UTF-8 inventory must fail, decoded {files:?}"));
        }
    };
    if !err.contains("not valid UTF-8") {
        return Err(format!("unexpected strict-decode error: {err}"));
    }
    Ok(())
}

#[test]
fn changed_files_decode_exotic_names_exact() -> Result<(), String> {
    // Discriminates NUL-delimited inventory (#4006): space and
    // non-ASCII names must decode byte-exact; the old line parser kept
    // git's C-quoted octal form. Asserts through the real
    // `changed_files` production path.
    let repo = names_repo("ripr-pr-evidence-names")?;
    run_git(&repo, &["init"])?;
    run_git(&repo, &["config", "user.email", "ripr@example.invalid"])?;
    run_git(&repo, &["config", "user.name", "RIPR Test"])?;
    write_repo_file(&repo, "base.txt", "base\n")?;
    run_git(&repo, &["add", "."])?;
    run_git(&repo, &["commit", "--no-gpg-sign", "-m", "initial"])?;
    write_repo_file(&repo, "sp ace.txt", "spaces\n")?;
    write_repo_file(&repo, "uni-\u{e9}.txt", "unicode\n")?;
    run_git(&repo, &["add", "-A"])?;
    run_git(&repo, &["commit", "--no-gpg-sign", "-m", "exotic"])?;

    let options = PrEvidenceOptions {
        base: "HEAD~1".to_string(),
        head: "HEAD".to_string(),
        ..PrEvidenceOptions::default()
    };
    let mut files = changed_files(&repo, &options)?;
    files.sort();
    let expected = vec!["sp ace.txt".to_string(), "uni-\u{e9}.txt".to_string()];
    fs::remove_dir_all(&repo).map_err(|err| format!("cleanup {}: {err}", repo.display()))?;
    if files != expected {
        return Err(format!(
            "exotic changed-file inventory mismatch: got {files:?}, want {expected:?}"
        ));
    }
    Ok(())
}

fn names_repo(name: &str) -> Result<PathBuf, String> {
    let unique = format!(
        "{}-{}-{}",
        name,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|err| format!("system clock before epoch: {err}"))?
            .as_nanos()
    );
    let path = std::env::temp_dir().join(unique);
    fs::create_dir_all(&path).map_err(|err| format!("create {}: {err}", path.display()))?;
    Ok(path)
}
