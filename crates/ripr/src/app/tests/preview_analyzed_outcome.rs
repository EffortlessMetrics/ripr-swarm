use crate::output::diff_report::{build_diff_report, render_diff_report_json};
use serde_json::Value;
use std::{fs, path::Path};

fn preview_entry(rendered: &str, context: &str) -> Result<Value, String> {
    let value: Value =
        serde_json::from_str(rendered).map_err(|error| format!("parse {context}: {error}"))?;
    value
        .get("preview_languages")
        .and_then(Value::as_array)
        .and_then(|entries| entries.first())
        .cloned()
        .ok_or_else(|| format!("{context} missing preview_languages[0]: {rendered}"))
}

fn write(path: &Path, contents: &str) -> Result<(), String> {
    fs::write(path, contents).map_err(|error| format!("write {}: {error}", path.display()))
}

fn temp_root(name: &str) -> Result<std::path::PathBuf, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| format!("system time: {error}"))?
        .as_nanos();
    let root = std::env::temp_dir().join(format!("ripr-{name}-{}-{stamp}", std::process::id()));
    fs::create_dir_all(&root).map_err(|error| format!("create {}: {error}", root.display()))?;
    Ok(root)
}

fn assert_renderer_agreement(
    output: &crate::CheckOutput,
    expected_enabled: bool,
    expected_analyzed: bool,
) -> Result<(), String> {
    let json = crate::render_check(output, &crate::OutputFormat::Json)?;
    let report = build_diff_report(
        output,
        "origin/main",
        "HEAD",
        Vec::new(),
        "target/ripr/receipts/test.json".to_string(),
    );
    let diff_json = render_diff_report_json(&report)?;
    for (context, rendered) in [
        ("check JSON", json.as_str()),
        ("diff report", diff_json.as_str()),
    ] {
        let preview = preview_entry(rendered, context)?;
        if preview.get("enabled").and_then(Value::as_bool) != Some(expected_enabled)
            || preview.get("analyzed").and_then(Value::as_bool) != Some(expected_analyzed)
        {
            return Err(format!(
                "{context} preview state disagreed with producer outcome: {preview}"
            ));
        }
    }
    Ok(())
}

#[test]
fn shared_preview_completion_predicate_fails_closed_for_every_non_success_status()
-> Result<(), String> {
    let advisory = crate::analysis::PreviewLanguageAdvisory {
        language: "python".to_string(),
        file_count: 1,
        sample_paths: vec!["src/app.py".to_string()],
        changed_paths: Vec::new(),
        javascript_file_count: 0,
        enabled: true,
        nested_packages: Vec::new(),
    };
    let dispatched = vec!["python".to_string()];
    if !advisory.analyzed(&[], &dispatched) {
        return Err(
            "an enabled routed run with a boundary-complete view row must be analyzed".to_string(),
        );
    }
    // Absence of a failure record is not positive work: without a
    // boundary-complete view row, the advisory reads not-analyzed even with
    // no run row at all (a never-dispatched adapter leaves no record).
    if advisory.analyzed(&[], &[]) {
        return Err(
            "an enabled advisory with no dispatched view row must not be analyzed".to_string(),
        );
    }
    // A dispatched row for another language does not complete this one.
    if advisory.analyzed(&[], &["typescript".to_string()]) {
        return Err("a typescript completion must not analyze a python advisory".to_string());
    }
    for status in [
        crate::analysis::LanguageRunStatus::Unavailable,
        crate::analysis::LanguageRunStatus::Partial,
        crate::analysis::LanguageRunStatus::Invalid,
        crate::analysis::LanguageRunStatus::Failed,
    ] {
        let runs = vec![crate::analysis::LanguageRun {
            language: "python".to_string(),
            status,
            reason: Some("producer did not complete".to_string()),
        }];
        if advisory.analyzed(&runs, &dispatched) {
            return Err(format!(
                "non-success status {status:?} claimed analyzed=true despite a completed row"
            ));
        }
    }
    Ok(())
}

#[test]
fn typescript_advisory_completes_on_the_javascript_row() -> Result<(), String> {
    // The TypeScript adapter analyzes JavaScript-family files under its own
    // advisory: a JavaScript-labeled boundary row completes an advisory with
    // JavaScript files even when no `typescript` row is present.
    let advisory = crate::analysis::PreviewLanguageAdvisory {
        language: "typescript".to_string(),
        file_count: 2,
        sample_paths: vec!["src/app.js".to_string()],
        javascript_file_count: 2,
        enabled: true,
        nested_packages: Vec::new(),
        changed_paths: Vec::new(),
    };
    if !advisory.analyzed(&[], &["javascript".to_string()]) {
        return Err(
            "a javascript boundary row must complete a JS-carrying typescript advisory".to_string(),
        );
    }
    // Without JavaScript files the advisory needs its own label.
    let ts_only = crate::analysis::PreviewLanguageAdvisory {
        language: "typescript".to_string(),
        file_count: 1,
        sample_paths: vec!["src/app.ts".to_string()],
        javascript_file_count: 0,
        enabled: true,
        nested_packages: Vec::new(),
        changed_paths: Vec::new(),
    };
    if ts_only.analyzed(&[], &["javascript".to_string()]) {
        return Err("a javascript row must not complete a TypeScript-only advisory".to_string());
    }
    Ok(())
}

#[cfg(feature = "lang-perl")]
#[test]
fn malformed_perl_adapter_run_is_enabled_but_not_analyzed_in_every_renderer() -> Result<(), String>
{
    let root = temp_root("preview-perl-invalid")?;
    let proof = (|| -> Result<(), String> {
        let facts = root.join("bad-facts.json");
        write(
            &facts,
            r#"{
  "schema_version": "ripr-perl-facts-v1",
  "packet_id": "perl-facts:repo:bad",
  "packet_status": "complete",
  "packet_fingerprint": "sha256:0000000000000000000000000000000000000000000000000000000000000000",
  "producer": {"name": "perl-lsp", "version": "0.0.0", "capabilities": ["syntax"]},
  "root": {"repo_relative": ".", "vcs_head": "abc", "path_style": "repo_relative"},
  "input": {"base": "origin/main", "head": "HEAD", "diff_id": null, "requested_fact_classes": []},
  "files": [], "owners": [], "changes": [], "tests": [], "oracles": [],
  "relations": [], "dynamic_boundaries": [], "verify_commands": [],
  "limitations": [], "provenance": []
}"#,
        )?;
        let diff = root.join("perl.diff");
        write(
            &diff,
            "diff --git a/lib/App.pm b/lib/App.pm\n--- /dev/null\n+++ b/lib/App.pm\n@@ -0,0 +1 @@\n+sub discount { return 0 }\n",
        )?;
        let config =
            crate::config::tests_only_parse("[languages]\nenabled = [\"rust\", \"perl\"]\n")?;
        let output = crate::app::check_workspace_with_config(
            crate::CheckInput {
                root: root.clone(),
                base: None,
                diff_file: Some(diff),
                mode: crate::Mode::Draft,
                format: crate::OutputFormat::Json,
                include_unchanged_tests: false,
                perl_facts_path: Some(facts),
                suppression_policy: None,
                git_timeout: None,
                git_candidate: None,
                scope: Default::default(),
            },
            &config,
        )?;
        let perl_run = output
            .language_runs
            .iter()
            .find(|run| run.language == "perl")
            .ok_or_else(|| "missing invalid Perl language_run".to_string())?;
        if perl_run.status != crate::analysis::LanguageRunStatus::Invalid {
            return Err(format!("expected invalid Perl run, got {perl_run:?}"));
        }
        assert_renderer_agreement(&output, true, false)?;
        let human = crate::render_check(&output, &crate::OutputFormat::Human)?;
        if !human.contains("did not complete successfully (invalid)")
            || human.contains("analyzed under preview support")
        {
            return Err(format!("human check is not failure-aware: {human}"));
        }
        Ok(())
    })();
    let cleanup =
        fs::remove_dir_all(&root).map_err(|error| format!("remove {}: {error}", root.display()));
    proof?;
    cleanup
}

/// Perl enabled with no fact packet: the run is `unavailable`, the note agrees
/// with one file ("1 Perl file was"), and the reason names what to pass in
/// user terms rather than an internal campaign reference (2026-09-27 re-walk).
#[cfg(feature = "lang-perl")]
#[test]
fn missing_perl_fact_packet_reason_is_user_facing() -> Result<(), String> {
    let root = temp_root("preview-perl-missing-packet")?;
    let proof = (|| -> Result<(), String> {
        let diff = root.join("perl.diff");
        write(
            &diff,
            "diff --git a/lib/App.pm b/lib/App.pm\n--- /dev/null\n+++ b/lib/App.pm\n@@ -0,0 +1 @@\n+sub discount { return 0 }\n",
        )?;
        let config =
            crate::config::tests_only_parse("[languages]\nenabled = [\"rust\", \"perl\"]\n")?;
        let output = crate::app::check_workspace_with_config(
            crate::CheckInput {
                root: root.clone(),
                base: None,
                diff_file: Some(diff),
                mode: crate::Mode::Draft,
                format: crate::OutputFormat::Json,
                include_unchanged_tests: false,
                perl_facts_path: None,
                suppression_policy: None,
                git_timeout: None,
                git_candidate: None,
                scope: Default::default(),
            },
            &config,
        )?;
        let perl_run = output
            .language_runs
            .iter()
            .find(|run| run.language == "perl")
            .ok_or_else(|| "missing Perl language_run".to_string())?;
        if perl_run.status != crate::analysis::LanguageRunStatus::Unavailable {
            return Err(format!("expected unavailable Perl run, got {perl_run:?}"));
        }
        let human = crate::render_check(&output, &crate::OutputFormat::Human)?;
        if !human.contains("so 1 Perl file was not analyzed") {
            return Err(format!("expected singular verb for one file: {human}"));
        }
        if !human.contains("--perl-facts <packet.json>") || human.contains("Campaign") {
            return Err(format!(
                "reason must name the flag, not a campaign: {human}"
            ));
        }
        Ok(())
    })();
    let cleanup =
        fs::remove_dir_all(&root).map_err(|error| format!("remove {}: {error}", root.display()));
    proof?;
    cleanup
}

/// The configured `cache_dir` runs through a non-directory (`blocker.txt/cache`).
/// Which layer refuses depends on the host: where the path cannot be resolved
/// the containment check refuses first ("refusing to write Perl facts cache",
/// #11601), otherwise `create_dir_all` fails ("failed to create Perl facts
/// cache dir"). Both are the real producer failure; the config advice is not.
#[cfg(feature = "lang-perl")]
fn names_cache_failure(text: &str) -> bool {
    text.contains("failed to create Perl facts cache dir")
        || text.contains("refusing to write Perl facts cache")
}

/// #6828: a *configured* managed Perl facts producer whose invocation fails
/// must not be reported as the generic "requires a fact packet" state the
/// user already satisfied. The typed limitation is `producer_failure` with
/// `inspect_failure` recovery and the `language_runs[]` reason carries the
/// real exporter failure — the funnel stays fail-closed (no Perl findings,
/// other languages unaffected).
///
/// The failure is made deterministic without spawning anything: the
/// configured `[perl].cache_dir` points under an existing *file*, so the
/// exporter cache directory cannot be created and the managed invocation
/// fails before any process is spawned.
#[cfg(feature = "lang-perl")]
#[test]
fn configured_producer_failure_is_typed_not_misattributed_to_missing_packet() -> Result<(), String>
{
    let root = temp_root("preview-perl-producer-failed")?;
    let proof = (|| -> Result<(), String> {
        // An existing file that the configured cache_dir tries to traverse
        // through, so `create_dir_all` fails deterministically on every host.
        write(&root.join("blocker.txt"), "not a directory")?;
        let diff = root.join("perl.diff");
        write(
            &diff,
            "diff --git a/lib/App.pm b/lib/App.pm\n--- /dev/null\n+++ b/lib/App.pm\n@@ -0,0 +1 @@\n+sub discount { return 0 }\n",
        )?;
        let config = crate::config::tests_only_parse(
            "[languages]\nenabled = [\"rust\", \"perl\"]\n\n[perl]\nproducer = \"perl-ripr-facts\"\ncache_dir = \"blocker.txt/cache\"\n",
        )?;
        let output = crate::app::check_workspace_with_config(
            crate::CheckInput {
                root: root.clone(),
                base: None,
                diff_file: Some(diff),
                mode: crate::Mode::Draft,
                format: crate::OutputFormat::Json,
                include_unchanged_tests: false,
                perl_facts_path: None,
                suppression_policy: None,
                git_timeout: None,
                git_candidate: None,
                scope: Default::default(),
            },
            &config,
        )?;

        // language_runs: the run is `failed` and its reason names the real
        // producer failure, not the already-followed configuration advice.
        let perl_run = output
            .language_runs
            .iter()
            .find(|run| run.language == "perl")
            .ok_or_else(|| "missing failed Perl language_run".to_string())?;
        if perl_run.status != crate::analysis::LanguageRunStatus::Failed {
            return Err(format!("expected failed Perl run, got {perl_run:?}"));
        }
        let reason = perl_run
            .reason
            .as_deref()
            .ok_or_else(|| "failed Perl run must carry a reason".to_string())?;
        if !names_cache_failure(reason) {
            return Err(format!(
                "language_runs reason must carry the real producer failure: {reason}"
            ));
        }
        if reason.contains("requires a fact packet") {
            return Err(format!(
                "language_runs reason must not re-advise the configuration the user already \
                 made: {reason}"
            ));
        }

        // Typed outcome limitation: producer_failure + inspect_failure, with
        // the cause in the bounded detail.
        let outcome = output
            .analysis_outcome
            .as_ref()
            .ok_or_else(|| "diff pipeline must project an analysis outcome".to_string())?;
        let limitation = outcome
            .limitations
            .iter()
            .find(|limitation| {
                limitation.kind == crate::analysis_outcome::AnalysisLimitationKind::ProducerFailure
            })
            .ok_or_else(|| {
                format!(
                    "expected a producer_failure limitation, got {:?}",
                    outcome.limitations
                )
            })?;
        if limitation.recovery.kind != crate::analysis_outcome::AnalysisRecoveryKind::InspectFailure
        {
            return Err(format!(
                "producer_failure recovery must be inspect_failure, got {:?}",
                limitation.recovery
            ));
        }
        let detail = limitation.bounded_detail.as_deref().unwrap_or_default();
        if !names_cache_failure(detail) {
            return Err(format!(
                "producer_failure limitation detail must carry the exporter failure: {detail}"
            ));
        }

        // Fail-closed shape: partial outcome, no Perl findings, Rust intact.
        if outcome.kind != crate::analysis_outcome::AnalysisOutcomeKind::PartialWithLimitations {
            return Err(format!(
                "a failed producer must keep the run partial_with_limitations, got {:?}",
                outcome.kind
            ));
        }
        if output
            .findings
            .iter()
            .any(|finding| finding.language == Some(crate::domain::LanguageId::Perl))
        {
            return Err("a failed producer must not emit Perl findings".to_string());
        }
        assert_renderer_agreement(&output, true, false)?;
        Ok(())
    })();
    let cleanup =
        fs::remove_dir_all(&root).map_err(|error| format!("remove {}: {error}", root.display()));
    proof?;
    cleanup
}

/// #6828 review follow-up: a configured producer whose invocation fails must
/// reach the typed record even when `[languages].enabled` does NOT name perl.
/// On success the produced packet adds Perl to the dispatched languages, so a
/// failed exporter must not make the failure vanish — the run is recorded as
/// `failed` with the real cause, not silently absent.
#[cfg(feature = "lang-perl")]
#[test]
fn producer_failure_is_recorded_even_when_perl_is_not_enabled() -> Result<(), String> {
    let root = temp_root("preview-perl-producer-failed-not-enabled")?;
    let proof = (|| -> Result<(), String> {
        write(&root.join("blocker.txt"), "not a directory")?;
        let diff = root.join("perl.diff");
        write(
            &diff,
            "diff --git a/lib/App.pm b/lib/App.pm\n--- /dev/null\n+++ b/lib/App.pm\n@@ -0,0 +1 @@\n+sub discount { return 0 }\n",
        )?;
        // Default [languages] (rust only): no perl enablement at all.
        let config = crate::config::tests_only_parse(
            "[perl]\nproducer = \"perl-ripr-facts\"\ncache_dir = \"blocker.txt/cache\"\n",
        )?;
        let output = crate::app::check_workspace_with_config(
            crate::CheckInput {
                root: root.clone(),
                base: None,
                diff_file: Some(diff),
                mode: crate::Mode::Draft,
                format: crate::OutputFormat::Json,
                include_unchanged_tests: false,
                perl_facts_path: None,
                suppression_policy: None,
                git_timeout: None,
                git_candidate: None,
                scope: Default::default(),
            },
            &config,
        )?;
        let perl_run = output
            .language_runs
            .iter()
            .find(|run| run.language == "perl")
            .ok_or_else(|| {
                format!(
                    "a configured producer's failure must be recorded in language_runs even \
                     without [languages] perl; runs: {:?}",
                    output.language_runs
                )
            })?;
        if perl_run.status != crate::analysis::LanguageRunStatus::Failed {
            return Err(format!("expected failed Perl run, got {perl_run:?}"));
        }
        let reason = perl_run.reason.as_deref().unwrap_or_default();
        if !names_cache_failure(reason) {
            return Err(format!("reason must carry the real failure: {reason}"));
        }
        if reason.contains("requires a fact packet") {
            return Err(format!(
                "reason must not re-advise the configuration the user already made: {reason}"
            ));
        }
        Ok(())
    })();
    let cleanup =
        fs::remove_dir_all(&root).map_err(|error| format!("remove {}: {error}", root.display()));
    proof?;
    cleanup
}

#[cfg(feature = "lang-typescript")]
fn typescript_output(enabled: bool) -> Result<(std::path::PathBuf, crate::CheckOutput), String> {
    let root = temp_root(if enabled {
        "preview-typescript-success"
    } else {
        "preview-typescript-disabled"
    })?;
    let diff = root.join("typescript.diff");
    write(
        &diff,
        "diff --git a/src/discount.ts b/src/discount.ts\n--- /dev/null\n+++ b/src/discount.ts\n@@ -0,0 +1 @@\n+export const discount = (amount: number) => amount > 10 ? amount - 1 : amount;\n",
    )?;
    let config = if enabled {
        crate::config::tests_only_parse("[languages]\nenabled = [\"rust\", \"typescript\"]\n")?
    } else {
        crate::config::tests_only_parse("[languages]\nenabled = [\"rust\"]\n")?
    };
    let output = crate::app::check_workspace_with_config(
        crate::CheckInput {
            root: root.clone(),
            base: None,
            diff_file: Some(diff),
            mode: crate::Mode::Draft,
            format: crate::OutputFormat::Json,
            include_unchanged_tests: false,
            perl_facts_path: None,
            suppression_policy: None,
            git_timeout: None,
            git_candidate: None,
            scope: Default::default(),
        },
        &config,
    )?;
    Ok((root, output))
}

#[cfg(feature = "lang-typescript")]
#[test]
fn successful_enabled_preview_run_is_analyzed_in_every_renderer() -> Result<(), String> {
    let (root, output) = typescript_output(true)?;
    let proof = assert_renderer_agreement(&output, true, true);
    let cleanup =
        fs::remove_dir_all(&root).map_err(|error| format!("remove {}: {error}", root.display()));
    proof?;
    cleanup
}

#[cfg(feature = "lang-typescript")]
#[test]
fn disabled_preview_run_is_not_enabled_or_analyzed_in_every_renderer() -> Result<(), String> {
    let (root, output) = typescript_output(false)?;
    let proof = assert_renderer_agreement(&output, false, false);
    let cleanup =
        fs::remove_dir_all(&root).map_err(|error| format!("remove {}: {error}", root.display()));
    proof?;
    cleanup
}

/// #4372 / RIPR-SPEC-0082: a changed file that the enabled TypeScript adapter
/// refuses (#3743 excluded path, or a generated name) is not counted as
/// analyzed, and is still disclosed as a typed skipped-scope limitation so the
/// outcome is never a silently complete result.
#[cfg(feature = "lang-typescript")]
fn typescript_output_for_paths(
    name: &str,
    paths: &[&str],
) -> Result<(std::path::PathBuf, crate::CheckOutput), String> {
    let root = temp_root(name)?;
    let diff = root.join("typescript.diff");
    let text = paths
        .iter()
        .map(|path| {
            format!(
                "diff --git a/{path} b/{path}\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1 @@\n\
                 +export const discount = (amount: number) => amount > 10 ? amount - 1 : amount;\n"
            )
        })
        .collect::<String>();
    write(&diff, &text)?;
    let config =
        crate::config::tests_only_parse("[languages]\nenabled = [\"rust\", \"typescript\"]\n")?;
    let output = crate::app::check_workspace_with_config(
        crate::CheckInput {
            root: root.clone(),
            base: None,
            diff_file: Some(diff),
            mode: crate::Mode::Draft,
            format: crate::OutputFormat::Json,
            include_unchanged_tests: false,
            perl_facts_path: None,
            suppression_policy: None,
            git_timeout: None,
            git_candidate: None,
            scope: Default::default(),
        },
        &config,
    )?;
    Ok((root, output))
}

#[cfg(feature = "lang-typescript")]
fn skipped_scope_limitation(json: &str) -> Result<(String, Value), String> {
    let value: Value =
        serde_json::from_str(json).map_err(|error| format!("parse check JSON: {error}"))?;
    let outcome = &value["analysis_outcome"]["outcome"];
    let kind = outcome["kind"].as_str().unwrap_or_default().to_string();
    let limitation = outcome["limitations"]
        .as_array()
        .and_then(|limitations| {
            limitations
                .iter()
                .find(|limitation| limitation["kind"] == "language_scope_unsupported")
        })
        .cloned()
        .ok_or_else(|| format!("missing language_scope_unsupported limitation: {json}"))?;
    Ok((kind, limitation))
}

#[cfg(feature = "lang-typescript")]
#[test]
fn excluded_only_typescript_diff_discloses_skipped_scope_in_human_and_json() -> Result<(), String> {
    let (root, output) =
        typescript_output_for_paths("preview-typescript-excluded-only", &["vendor/lib.ts"])?;
    let proof = (|| -> Result<(), String> {
        let json = crate::render_check(&output, &crate::OutputFormat::Json)?;
        let (kind, limitation) = skipped_scope_limitation(&json)?;
        if kind != "partial_with_limitations"
            || limitation["producer_stage"] != "language_adapter"
            || limitation["affected_items"] != 1
            || !limitation["recovery"]["detail"]
                .as_str()
                .is_some_and(|detail| detail.contains("vendor/lib.ts"))
        {
            return Err(format!("excluded file not disclosed as skipped: {json}"));
        }
        let human = crate::render_check(&output, &crate::OutputFormat::Human)?;
        if !human.contains("Analysis outcome: limitations below (analysis incomplete)")
            || !human.contains("Limitation: some files were not fully analyzed during language analysis; affected items: 1;")
            || !human.contains("vendor/lib.ts")
            || human.contains("analyzed under preview support")
        {
            return Err(format!("human output hides the skipped file: {human}"));
        }
        Ok(())
    })();
    let cleanup =
        fs::remove_dir_all(&root).map_err(|error| format!("remove {}: {error}", root.display()));
    proof?;
    cleanup
}

#[cfg(feature = "lang-typescript")]
#[test]
fn mixed_typescript_diff_counts_only_accepted_files_and_discloses_the_skipped() -> Result<(), String>
{
    let (root, output) = typescript_output_for_paths(
        "preview-typescript-mixed-excluded",
        &["src/discount.ts", "vendor/lib.ts"],
    )?;
    let proof = (|| -> Result<(), String> {
        let json = crate::render_check(&output, &crate::OutputFormat::Json)?;
        let preview = preview_entry(&json, "check JSON")?;
        if preview["file_count"] != 1 || preview["sample_paths"][0] != "src/discount.ts" {
            return Err(format!(
                "analyzed count includes the excluded file: {preview}"
            ));
        }
        let (_, limitation) = skipped_scope_limitation(&json)?;
        if limitation["affected_items"] != 1 {
            return Err(format!("skipped count wrong: {limitation}"));
        }
        let human = crate::render_check(&output, &crate::OutputFormat::Human)?;
        if !human.contains("Note: 1 TypeScript file analyzed under preview support") {
            return Err(format!("control file lost its preview note: {human}"));
        }
        Ok(())
    })();
    let cleanup =
        fs::remove_dir_all(&root).map_err(|error| format!("remove {}: {error}", root.display()));
    proof?;
    cleanup
}

/// Real-repo finding (bat): a Rust-only change was reported as partial
/// because an unrelated, deeply nested Python fixture exceeded the Python
/// parse budget. A refusal in a language the diff does not touch must not
/// degrade the outcome; the same refusal must still surface when the diff
/// does touch Python.
#[cfg(feature = "lang-python")]
fn python_refusal_limitation_kinds(name: &str, changed: &[&str]) -> Result<Vec<String>, String> {
    let nested = format!("x = {}1{}\n", "(".repeat(200), ")".repeat(200));
    limitation_kinds_for_preview_diff(name, "python", ("fixture.py", &nested), changed)
}

/// Shared body: a Rust crate plus one refused preview-language fixture, then
/// the outcome limitation kinds for a diff over `changed`.
#[cfg(any(feature = "lang-python", feature = "lang-typescript"))]
fn limitation_kinds_for_preview_diff(
    name: &str,
    enabled: &str,
    fixture: (&str, &str),
    changed: &[&str],
) -> Result<Vec<String>, String> {
    let root = temp_root(name)?;
    fs::create_dir_all(root.join("src")).map_err(|error| format!("create src: {error}"))?;
    write(
        &root.join("src/lib.rs"),
        "pub fn discount(amount: u32) -> u32 {\n    if amount > 10 { amount - 1 } else { amount }\n}\n",
    )?;
    write(&root.join(fixture.0), fixture.1)?;
    let diff = root.join("change.diff");
    let text = changed
        .iter()
        .map(|path| {
            let body = if path.ends_with(".rs") {
                "+pub fn discount(amount: u32) -> u32 {\n"
            } else if path.ends_with(".py") {
                "+x = 1\n"
            } else {
                "+export const x = 1;\n"
            };
            format!(
                "diff --git a/{path} b/{path}\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1 @@\n{body}"
            )
        })
        .collect::<String>();
    write(&diff, &text)?;
    let config = crate::config::tests_only_parse(&format!(
        "[languages]\nenabled = [\"rust\", \"{enabled}\"]\n"
    ))?;
    let output = crate::app::check_workspace_with_config(
        crate::CheckInput {
            root,
            base: None,
            diff_file: Some(diff),
            mode: crate::Mode::Draft,
            format: crate::OutputFormat::Json,
            include_unchanged_tests: false,
            perl_facts_path: None,
            suppression_policy: None,
            git_timeout: None,
            git_candidate: None,
            scope: Default::default(),
        },
        &config,
    )?;
    let json = crate::render_check(&output, &crate::OutputFormat::Json)?;
    let value: Value = serde_json::from_str(&json).map_err(|error| format!("parse: {error}"))?;
    let outcome = value
        .get("analysis_outcome")
        .ok_or_else(|| format!("missing analysis_outcome: {json}"))?;
    let limitations = outcome
        .pointer("/outcome/limitations")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("missing limitations: {outcome}"))?;
    Ok(limitations
        .iter()
        .filter_map(|entry| entry.get("kind").and_then(Value::as_str).map(str::to_owned))
        .collect())
}

#[cfg(feature = "lang-python")]
#[test]
fn unrelated_python_refusal_does_not_degrade_a_rust_only_diff() -> Result<(), String> {
    let rust_only = python_refusal_limitation_kinds("python-refusal-rust-only", &["src/lib.rs"])?;
    assert!(
        rust_only.is_empty(),
        "a Python file the diff does not touch must not add limitations: {rust_only:?}"
    );
    let touches_python =
        python_refusal_limitation_kinds("python-refusal-touched", &["src/lib.rs", "fixture.py"])?;
    assert!(
        touches_python
            .iter()
            .any(|kind| kind == "language_scope_unsupported"),
        "the refusal must remain when the diff touches Python: {touches_python:?}"
    );
    Ok(())
}

/// #5421: `.js` routes to the TypeScript adapter (which `[languages]` enables
/// as `typescript`), so a `.js`-only change counts as touching that adapter's
/// language and the adapter's parse refusal of that changed file still
/// qualifies the diff. The gate compares against the adapter's language, so a
/// `.js` path must not read as "another language". A Rust-only diff stays
/// complete.
#[cfg(feature = "lang-typescript")]
#[test]
fn javascript_diff_keeps_the_typescript_adapter_refusal() -> Result<(), String> {
    // Past the TypeScript adapter's 2_000-level PARSE_NESTING_BUDGET.
    let depth = 2_500;
    let nested = format!(
        "export const deep = {}1{};\n",
        "(".repeat(depth),
        ")".repeat(depth)
    );
    let fixture = ("src/app.js", nested.as_str());
    let rust_only = limitation_kinds_for_preview_diff(
        "ts-refusal-rust-only",
        "typescript",
        fixture,
        &["src/lib.rs"],
    )?;
    assert!(
        rust_only.is_empty(),
        "a TypeScript file the diff does not touch must not add limitations: {rust_only:?}"
    );
    let touches_javascript = limitation_kinds_for_preview_diff(
        "ts-refusal-js-touched",
        "typescript",
        fixture,
        &["src/lib.rs", "src/app.js"],
    )?;
    assert!(
        touches_javascript
            .iter()
            .any(|kind| kind == "language_scope_unsupported"),
        "a .js change must keep the TypeScript adapter's refusal: {touches_javascript:?}"
    );
    Ok(())
}

/// The dispatch-evidence projection is status-exact: a `partial` adapter run
/// proves dispatch (its limitations are disclosed separately), while
/// `no_current_scope`, `unavailable`, `failed` and `not_selected` never do.
#[test]
fn dispatched_preview_languages_reads_partial_as_dispatch_evidence() {
    use ripr_contract::analysis::language_outcome::{
        DiffCompleteness, LanguageCompletenessRow, LanguageCompletenessView, LanguageDisclosure,
        LanguageOutcomeStatus, OutcomeMode,
    };
    let row = |label: &str, status: LanguageOutcomeStatus| LanguageCompletenessRow {
        label: label.to_string(),
        status,
        findings: 0,
        limitations: Vec::new(),
        disclosure: LanguageDisclosure::Silent,
    };
    let view = LanguageCompletenessView {
        mode: OutcomeMode::Diff,
        completeness: DiffCompleteness::Incomplete,
        rows: vec![
            row("javascript", LanguageOutcomeStatus::CompleteZero),
            row("perl", LanguageOutcomeStatus::Unavailable),
            row("python", LanguageOutcomeStatus::NoCurrentScope),
            row("typescript", LanguageOutcomeStatus::Partial),
        ],
        total_findings: 0,
        public_runs: Vec::new(),
    };
    assert_eq!(
        crate::analysis::dispatched_preview_languages(&Some(view)),
        vec!["javascript".to_string(), "typescript".to_string()]
    );
}
