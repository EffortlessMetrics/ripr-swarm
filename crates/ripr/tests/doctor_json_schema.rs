//! The published `ripr doctor --json` schema, checked against bytes the real
//! command wrote (#5214).
//!
//! `schemas/ripr/doctor.schema.json` describes per-run bytes written to stdout. A hand-written
//! `tests/fixtures/verification/ripr/doctor.valid.json` therefore lets the
//! schema confirm itself while the producer drifts, which is exactly what the
//! repair-attempt contract row records for the same situation. This target is
//! the narrower authority: it reads the published schema and checks the
//! document the production path actually emitted, then runs the negative
//! experiment that proves the checker rejects drift rather than accepting
//! everything.

use serde_json::Value;

#[path = "common/published_schema.rs"]
mod published_schema;
use published_schema::check;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static FIXTURE_COUNTER: AtomicU64 = AtomicU64::new(0);

fn published_schema() -> Result<Value, String> {
    published_schema::read("schemas/ripr/doctor.schema.json")
}

fn fixture_root(label: &str) -> Result<PathBuf, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-doctor-schema-{label}-{}-{stamp}-{}",
        std::process::id(),
        FIXTURE_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    for dir in ["src", "lib", "t"] {
        std::fs::create_dir_all(root.join(dir))
            .map_err(|error| format!("create {dir}: {error}"))?;
    }
    for (path, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"doctor-schema-fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        ),
        ("src/lib.rs", "pub fn placeholder() {}\n"),
        // An explicit enabled set keeps Python detected and disabled, so the
        // preview-language gap and the detected/enabled distinction are both
        // exercised by real emitted bytes. The Bun profile exercises the
        // nullable bridge-hints arm with a real path.
        (
            "ripr.toml",
            "[languages]\nenabled = [\"rust\"]\n[profiles.bun_ub]\ntest_roots = [\"bun-tests\"]\nbridge_hints = \"custom/bridge-hints.toml\"\n",
        ),
        (
            "pyproject.toml",
            "[project]\nname = \"fixture\"\nversion = \"0.1.0\"\n",
        ),
        ("Makefile.PL", "use ExtUtils::MakeMaker;\n"),
        ("lib/Pricing.pm", "package Pricing;\n1;\n"),
        ("t/pricing.t", "use Test::More;\ndone_testing();\n"),
        // Source this build does not read, for `unanalyzed_source_languages`.
        (
            if cfg!(feature = "lang-go") {
                "tool.java"
            } else {
                "tool.go"
            },
            "package main\n\nfunc main() {}\n",
        ),
    ] {
        std::fs::write(root.join(path), text).map_err(|error| format!("write {path}: {error}"))?;
    }
    Ok(root)
}

fn doctor_json_output(root: &Path, extra_args: &[&str]) -> Result<std::process::Output, String> {
    doctor_json_output_with_environment(root, extra_args, |_| {})
}

fn doctor_json_output_with_environment(
    root: &Path,
    extra_args: &[&str],
    environment: impl FnOnce(&mut Command),
) -> Result<std::process::Output, String> {
    let root_arg = root.display().to_string();
    let mut args = vec!["doctor", "--root", root_arg.as_str(), "--json"];
    args.extend_from_slice(extra_args);
    let mut command = Command::new(env!("CARGO_BIN_EXE_ripr"));
    command.args(&args);
    environment(&mut command);
    let output = command
        .output()
        .map_err(|error| format!("spawn doctor: {error}"))?;
    if output.stdout.is_empty() {
        return Err(format!(
            "doctor --json wrote no stdout; stderr:\n{}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(output)
}

fn doctor_json(root: &Path) -> Result<Value, String> {
    let output = doctor_json_output(root, &[])?;
    serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "doctor JSON did not parse: {error}\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

/// Reach the public source-build wiring with an explicit compiler that cannot
/// run. The same process environment must still permit the analysis profile's
/// PATH probe, so a missing SDK cannot accidentally satisfy this regression.
#[test]
fn source_build_doctor_json_refuses_missing_explicit_compiler() -> Result<(), String> {
    let root = fixture_root("explicit-compiler")?;
    let missing = root.join("missing compiler");
    let environment = |command: &mut Command| {
        command
            .env("RUSTC", &missing)
            .env("CARGO_BUILD_RUSTC", "rustc");
    };
    let analysis = doctor_json_output_with_environment(&root, &[], environment);
    let build =
        doctor_json_output_with_environment(&root, &["--profile", "source-build"], environment);
    let cargo_build =
        doctor_json_output_with_environment(&root, &["--profile", "source-build"], |command| {
            command
                .env_remove("RUSTC")
                .env("CARGO_BUILD_RUSTC", &missing);
        });
    let _ = std::fs::remove_dir_all(&root);
    let analysis = analysis?;
    let analysis: Value =
        serde_json::from_slice(&analysis.stdout).map_err(|error| error.to_string())?;
    let rustc = |document: &Value| {
        document["checks"]
            .as_array()
            .and_then(|checks| checks.iter().find(|check| check["name"] == "tool_rustc"))
            .cloned()
            .ok_or_else(|| format!("missing rustc check: {document}"))
    };
    let analysis_check = rustc(&analysis)?;
    assert_eq!(analysis_check["status"], "pass", "{analysis}");
    for (selector, build) in [("RUSTC", build), ("CARGO_BUILD_RUSTC", cargo_build)] {
        let build = build?;
        let document: Value =
            serde_json::from_slice(&build.stdout).map_err(|error| error.to_string())?;
        let build_check = rustc(&document)?;
        assert_eq!(build_check["status"], "fail", "{document}");
        assert_eq!(document["profile"], "source-build");
        assert_eq!(build.status.code(), Some(3));
        assert_eq!(
            build_check["evidence"],
            format!("{selector} compiler: rustc not available; fix or unset {selector}")
        );
    }
    Ok(())
}

/// #9807: the default `--json` document must be byte-stable across runs that
/// changed nothing, and `--timings` must be the opt-in that restores the
/// volatile timing fields.
#[test]
fn doctor_json_is_byte_stable_across_runs_and_timings_opts_in() -> Result<(), String> {
    let root = fixture_root("stable")?;
    let first = doctor_json_output(&root, &[]);
    let second = doctor_json_output(&root, &[]);
    let timed = doctor_json_output(&root, &["--timings"]);
    let _ = std::fs::remove_dir_all(&root);
    let first = String::from_utf8(first?.stdout).map_err(|error| format!("utf8: {error}"))?;
    let second = String::from_utf8(second?.stdout).map_err(|error| format!("utf8: {error}"))?;
    let timed = String::from_utf8(timed?.stdout).map_err(|error| format!("utf8: {error}"))?;

    if first != second {
        return Err(format!(
            "default doctor --json was not byte-stable across two identical runs (#9807):\nfirst:\n{first}\nsecond:\n{second}"
        ));
    }
    for volatile in ["elapsed_ms", "\"segments\""] {
        if first.contains(volatile) {
            return Err(format!(
                "default doctor --json must omit the volatile field {volatile} (#9807):\n{first}"
            ));
        }
        if !timed.contains(volatile) {
            return Err(format!(
                "doctor --json --timings must restore the volatile field {volatile} (#9807):\n{timed}"
            ));
        }
    }
    // The timed projection is the pre-#9807 shape: everything else matches.
    for pinned in [
        "\"schema_version\": \"0.4\"",
        "\"status\":",
        "\"checks\":",
        "\"cache\":",
    ] {
        if !first.contains(pinned) {
            return Err(format!(
                "byte-stable doctor --json lost a pinned field {pinned:?} (#9807):\n{first}"
            ));
        }
    }
    Ok(())
}

#[test]
fn the_checker_covers_every_keyword_the_published_schema_uses() -> Result<(), String> {
    let schema = published_schema()?;
    let found = published_schema::unsupported_keywords(&schema);
    if !found.is_empty() {
        return Err(format!(
            "the conformance checker ignores these published keywords, so it would under-check the schema: {found:?}"
        ));
    }
    Ok(())
}

#[test]
fn explicit_empty_root_requires_a_failed_root_directory_check() -> Result<(), String> {
    let schema = published_schema()?;
    let cwd = tempfile::tempdir().map_err(|error| error.to_string())?;
    for profile in ["analysis", "source-build"] {
        let out =
            doctor_json_output_with_environment(Path::new(""), &["--profile", profile], |cmd| {
                cmd.current_dir(cwd.path());
            })?;
        assert_eq!(out.status.code(), Some(3));
        let report: Value =
            serde_json::from_slice(&out.stdout).map_err(|error| error.to_string())?;
        assert_eq!(report["root"], "");
        assert_eq!(report["status"], "fail");
        assert_eq!(report["profile"], profile);
        let checks = report["checks"].as_array().ok_or("missing doctor checks")?;
        let index = checks
            .iter()
            .position(|row| row["name"] == "root_directory")
            .ok_or("missing root_directory check")?;
        assert_eq!(checks[index]["status"], "fail");
        check(&report, &schema, &schema, "doctor")?;

        for (field, value) in [("status", Value::from("pass")), ("root", Value::Null)] {
            let mut invalid = report.clone();
            invalid[field] = value;
            assert_rejected(field, &invalid, &schema)?;
        }
        let mut no_root = report.clone();
        no_root
            .as_object_mut()
            .ok_or("expected doctor object")?
            .remove("root");
        assert_rejected("missing root", &no_root, &schema)?;

        let mut unrelated = report.clone();
        unrelated["checks"][index]["name"] = Value::from("tool_git");
        assert_rejected("only an unrelated check failed", &unrelated, &schema)?;
        let mut passing_root = report.clone();
        passing_root["checks"][index]["status"] = Value::from("pass");
        assert_rejected("root_directory passed", &passing_root, &schema)?;

        // Check order is outside the contract.
        let mut reordered = report;
        reordered["checks"]
            .as_array_mut()
            .ok_or("missing checks")?
            .reverse();
        check(&reordered, &schema, &schema, "doctor")?;
    }
    Ok(())
}

/// The production document must satisfy the published contract: every field it
/// emits is declared, every declared requirement it carries, and every pinned
/// value it matches. This is the narrower authority named for
/// `schemas/ripr/doctor.schema.json`.
#[test]
fn doctor_json_conforms_to_the_published_schema() -> Result<(), String> {
    let schema = published_schema()?;
    let root = fixture_root("conforms")?;
    let document = doctor_json(&root);
    let _ = std::fs::remove_dir_all(&root);
    let document = document?;

    check(&document, &schema, &schema, "doctor")?;

    // The conformance helper must not pass vacuously: the emitted document has
    // to actually exercise the newly typed fields, or this proves only that a
    // sparse root conforms.
    for field in [
        "detected_languages",
        "unanalyzed_source_languages",
        "config_defaults",
        "cache",
        "test_surfaces",
        "perl_preview",
        "binary",
    ] {
        if document.get(field).is_none_or(Value::is_null) {
            return Err(format!(
                "the fixture root must exercise `{field}`, or this contract proves nothing: {document}"
            ));
        }
    }
    // Optional in the schema (added within 0.4), but the producer always
    // emits both, so a live document that drops either has regressed.
    let entries = document["detected_languages"]
        .as_array()
        .ok_or_else(|| format!("detected_languages must be an array: {document}"))?;
    for entry in entries {
        for key in ["availability_state", "remediation"] {
            if entry.get(key).is_none() {
                return Err(format!(
                    "the producer must emit `{key}` for every detected language: {entry}"
                ));
            }
        }
    }
    if document["config_defaults"]["bun_ub_bridge_hints"]
        .as_str()
        .is_none_or(str::is_empty)
    {
        return Err(format!(
            "the fixture profile must exercise `bun_ub_bridge_hints` with a real path: {document}"
        ));
    }
    // Gaps are suggested only for preview languages whose adapter is compiled
    // in, so a rust-only binary must omit the field rather than an empty tip.
    if cfg!(feature = "lang-python") {
        if document
            .get("preview_language_gaps")
            .is_none_or(Value::is_null)
        {
            return Err(format!(
                "the fixture root must exercise `preview_language_gaps`, or this contract proves nothing: {document}"
            ));
        }
    } else if document
        .get("preview_language_gaps")
        .is_some_and(|gaps| !gaps.is_null())
    {
        return Err(format!(
            "without the python adapter no gap may be suggested: {document}"
        ));
    }
    Ok(())
}

/// Assert the published schema **rejects** `document`. Each caller names the
/// shape it mutated, so a failure says which negative stopped being enforced.
fn assert_rejected(label: &str, document: &Value, schema: &Value) -> Result<(), String> {
    match check(document, schema, schema, "doctor") {
        Ok(()) => Err(format!(
            "the published doctor schema accepted a document the contract forbids: {label}"
        )),
        Err(error) => {
            println!("rejected as expected ({label}): {error}");
            Ok(())
        }
    }
}

/// The negative experiment for the conformance helper. Without it a checker
/// that accepted everything would still report every real document as
/// conformant, and each case below is a shape this change could plausibly have
/// shipped.
#[test]
fn published_doctor_schema_rejects_documents_the_schema_forbids() -> Result<(), String> {
    let schema = published_schema()?;
    let root = fixture_root("negative")?;
    let base = doctor_json(&root);
    let _ = std::fs::remove_dir_all(&root);
    let base = base?;

    // The positive control first: an unmutated emitted document conforms.
    check(&base, &schema, &schema, "doctor")
        .map_err(|error| format!("a conformant document was rejected: {error}"))?;

    // The field schema 0.3 published and 0.4 removed.
    let mut resurrected_sections = base.clone();
    resurrected_sections["sections"] = Value::Array(Vec::new());
    assert_rejected("resurrected sections array", &resurrected_sections, &schema)?;

    let mut unknown_field = base.clone();
    unknown_field["detected"] = Value::Array(Vec::new());
    assert_rejected("undeclared top-level field", &unknown_field, &schema)?;

    let mut unpinned_version = base.clone();
    unpinned_version["schema_version"] = Value::String("0.3".to_string());
    assert_rejected("stale schema_version", &unpinned_version, &schema)?;

    let mut missing_required = base.clone();
    if let Some(object) = missing_required.as_object_mut() {
        object.remove("cache");
    }
    assert_rejected("missing required cache", &missing_required, &schema)?;

    // #5214 review (B2): `cache` is always an object in a released document, so
    // a null here is a shape the contract must refuse. Accepting it would let a
    // producer that dropped the cache assignment keep validating, which is the
    // mirror image of the dead `sections` array this change removes.
    let mut null_cache = base.clone();
    null_cache["cache"] = Value::Null;
    assert_rejected("null cache", &null_cache, &schema)?;

    // The same argument for `binary`: `probe_binary_identity` has no unknown
    // state, so the key is present-and-an-object or absent, never null.
    let mut null_binary = base.clone();
    null_binary["binary"] = Value::Null;
    assert_rejected("null binary identity", &null_binary, &schema)?;

    let mut unlisted_check_status = base.clone();
    unlisted_check_status["checks"][0]["status"] = Value::String("maybe".to_string());
    assert_rejected("unlisted check status", &unlisted_check_status, &schema)?;

    let mut unknown_language_tier = base.clone();
    unknown_language_tier["detected_languages"][0]["status"] =
        Value::String("generally_supported".to_string());
    assert_rejected("unlisted language tier", &unknown_language_tier, &schema)?;

    // #2961: `availability_state` is a closed vocabulary (the resolver's nine
    // states, or null when the config could not be loaded). An unlisted
    // spelling and a missing key must both be refused.
    let mut unlisted_availability_state = base.clone();
    unlisted_availability_state["detected_languages"][0]["availability_state"] =
        Value::String("probably_available".to_string());
    assert_rejected(
        "unlisted availability state",
        &unlisted_availability_state,
        &schema,
    )?;

    // The two fields were added within schema 0.4, so they are optional: a 0.4
    // document written before they existed must still validate. The producer
    // side of that bargain is asserted in the conformance test, which fails
    // when a live document omits either key.
    let mut earlier_document = base.clone();
    if let Some(object) = earlier_document["detected_languages"][0].as_object_mut() {
        object.remove("availability_state");
        object.remove("remediation");
    }
    check(&earlier_document, &schema, &schema, "doctor")
        .map_err(|error| format!("an earlier 0.4 document was rejected: {error}"))?;

    let mut unknown_exporter_state = base.clone();
    unknown_exporter_state["perl_preview"]["exporter"]["state"] =
        Value::String("probably_works".to_string());
    assert_rejected("untyped exporter state", &unknown_exporter_state, &schema)?;

    let mut wrong_nested_type = base.clone();
    wrong_nested_type["cache"]["size_bytes"] = Value::String("0 B".to_string());
    assert_rejected("stringified byte count", &wrong_nested_type, &schema)?;

    let mut undeclared_nested_field = base.clone();
    undeclared_nested_field["cache"]["free_form_note"] = Value::String("hello".to_string());
    assert_rejected("undeclared nested field", &undeclared_nested_field, &schema)?;

    // #7663 review: `cache.artifact_ignore` is a `oneOf` union — the plain
    // string verdicts (`no_artifacts` / `ignored` / `not_checked`) or an
    // `unignored` object carrying the exact warning line. Each arm must
    // discriminate: an unlisted string is neither arm, an empty object
    // misses the required `unignored` key, and an `unignored` without its
    // warning line claims evidence it does not carry.
    let mut unlisted_verdict = base.clone();
    unlisted_verdict["cache"]["artifact_ignore"] = Value::String("unknown".to_string());
    assert_rejected(
        "unlisted artifact-ignore verdict",
        &unlisted_verdict,
        &schema,
    )?;

    let mut empty_object = base.clone();
    empty_object["cache"]["artifact_ignore"] = serde_json::json!({});
    assert_rejected("empty artifact-ignore object", &empty_object, &schema)?;

    let mut warningless_unignored = base.clone();
    warningless_unignored["cache"]["artifact_ignore"] = serde_json::json!({"unignored": {}});
    assert_rejected(
        "unignored without its warning line",
        &warningless_unignored,
        &schema,
    )?;

    // The positive counterpart: a fully populated `unignored` arm stays legal,
    // because that is the shape an un-ignored artifact root actually emits.
    let mut populated_unignored = base.clone();
    populated_unignored["cache"]["artifact_ignore"] =
        serde_json::json!({"unignored": {"warning": "warning: add target/ripr/ to .gitignore"}});
    check(&populated_unignored, &schema, &schema, "doctor").map_err(|error| {
        format!("a populated unignored artifact-ignore must stay legal: {error}")
    })?;

    // #8276: `cache.artifact_tracking` is its own `oneOf` union, not a new
    // `artifact_ignore` arm. Each arm must discriminate.
    let mut unlisted_tracking = base.clone();
    unlisted_tracking["cache"]["artifact_tracking"] = Value::String("ignored".to_string());
    assert_rejected(
        "unlisted artifact-tracking verdict",
        &unlisted_tracking,
        &schema,
    )?;

    let mut warningless_tracked = base.clone();
    warningless_tracked["cache"]["artifact_tracking"] = serde_json::json!({"tracked": {}});
    assert_rejected(
        "tracked without its warning line",
        &warningless_tracked,
        &schema,
    )?;

    let mut missing_tracking = base.clone();
    if let Some(cache) = missing_tracking["cache"].as_object_mut() {
        cache.remove("artifact_tracking");
    }
    assert_rejected("missing artifact_tracking", &missing_tracking, &schema)?;

    let mut populated_tracked = base.clone();
    populated_tracked["cache"]["artifact_tracking"] =
        serde_json::json!({"tracked": {"warning": "! untrack with git rm --cached"}});
    check(&populated_tracked, &schema, &schema, "doctor").map_err(|error| {
        format!("a populated tracked artifact-tracking must stay legal: {error}")
    })?;

    let mut wrong_test_surface_type = base.clone();
    wrong_test_surface_type["test_surfaces"] = Value::String("rust".to_string());
    assert_rejected(
        "stringified test_surfaces",
        &wrong_test_surface_type,
        &schema,
    )?;

    let mut conflated_enabled_language = base.clone();
    // The acceptance-1 trap as a schema question: a detected language entry
    // that omits whether the configuration enables it would leave a consumer
    // unable to tell detected-but-skipped from detected-and-analyzed.
    if let Some(object) = conflated_enabled_language["detected_languages"][0].as_object_mut() {
        object.remove("enabled");
    }
    assert_rejected(
        "detected language without its enabled state",
        &conflated_enabled_language,
        &schema,
    )?;

    // The positive counterpart: `perl_preview: null` stays legal, because "no
    // Perl project here" is a state the schema must admit rather than reject.
    let mut no_perl = base.clone();
    no_perl["perl_preview"] = Value::Null;
    check(&no_perl, &schema, &schema, "doctor")
        .map_err(|error| format!("an explicit null perl_preview must stay legal: {error}"))?;

    Ok(())
}

/// #6986: a recovery state emits `canonical_next_action` through the real
/// command, the document still conforms to the published schema, and the
/// runnable-command root omits the member.
/// #16387 review: a capped cache or Perl count walk adds `cache.size_partial`
/// / `perl_preview.counts_partial`, present only when true. The published
/// schema must admit both markers on a real emitted document and refuse a
/// `false` (the producer omits a complete walk's marker) or a misplaced one.
#[test]
fn published_doctor_schema_admits_the_partial_walk_markers() -> Result<(), String> {
    let schema = published_schema()?;
    let root = fixture_root("partial-markers")?;
    let base = doctor_json(&root);
    let _ = std::fs::remove_dir_all(&root);
    let base = base?;
    if base["perl_preview"].as_object().is_none() {
        return Err(format!(
            "the fixture root must exercise `perl_preview`: {base}"
        ));
    }

    let mut partial = base.clone();
    partial["cache"]["size_partial"] = Value::Bool(true);
    partial["perl_preview"]["counts_partial"] = Value::Bool(true);
    check(&partial, &schema, &schema, "doctor")
        .map_err(|error| format!("a capped-walk document was rejected: {error}"))?;

    let mut false_cache = base.clone();
    false_cache["cache"]["size_partial"] = Value::Bool(false);
    assert_rejected("cache.size_partial false", &false_cache, &schema)?;

    let mut false_perl = base.clone();
    false_perl["perl_preview"]["counts_partial"] = Value::Bool(false);
    assert_rejected("perl_preview.counts_partial false", &false_perl, &schema)?;

    let mut misplaced = base.clone();
    misplaced["cache"]["counts_partial"] = Value::Bool(true);
    assert_rejected("counts_partial on cache", &misplaced, &schema)?;
    Ok(())
}

#[test]
fn doctor_json_names_the_canonical_recovery_only_when_setup_needs_one() -> Result<(), String> {
    let schema = published_schema()?;
    let root = fixture_root("recovery")?;
    let healthy = doctor_json(&root);
    let broken = std::fs::write(root.join("ripr.toml"), "this is = not [valid toml")
        .map_err(|error| format!("break ripr.toml: {error}"))
        .and_then(|()| doctor_json(&root));
    let _ = std::fs::remove_dir_all(&root);
    let healthy = healthy?;
    let broken = broken?;

    if healthy.get("canonical_next_action").is_some() {
        return Err(format!(
            "a runnable first command must not carry a recovery action: {healthy}"
        ));
    }
    check(&broken, &schema, &schema, "doctor")?;
    let action = broken
        .get("canonical_next_action")
        .ok_or_else(|| format!("an unloadable config must name a recovery: {broken}"))?;
    if action["stop"]["kind"] != "doctor_recovery" || action["stop"]["check_name"] != "config" {
        return Err(format!("expected the config recovery stop: {action}"));
    }
    Ok(())
}

/// #2615: with no `ripr.toml`, a detected language whose adapter this binary
/// lacks is absent from the enabled set because it is not compiled, so its
/// row reads `detected_not_compiled` and carries the build route `check` and
/// `pilot` print. An explicit `[languages] enabled` that omits it stays an
/// intentional opt-out with no install guidance.
#[test]
fn doctor_json_gives_an_uncompiled_language_its_build_route_without_a_config() -> Result<(), String>
{
    let root = fixture_root("uncompiled-language")?;
    let perl_row = |document: &Value| -> Result<Value, String> {
        document["detected_languages"]
            .as_array()
            .and_then(|rows| rows.iter().find(|row| row["language"] == "perl"))
            .cloned()
            .ok_or_else(|| format!("doctor detected no Perl row:\n{document:#}"))
    };
    let opted_out = perl_row(&doctor_json(&root)?)?;
    if opted_out["adapter_available"] == Value::Bool(true) {
        // A `lang-perl` build has no uncompiled row to report.
        let _ = std::fs::remove_dir_all(&root);
        return Ok(());
    }
    assert_eq!(
        opted_out["availability_state"], "not_enabled",
        "{opted_out:#}"
    );
    assert_eq!(
        opted_out["remediation"],
        Value::Array(Vec::new()),
        "an explicit opt-out gets no install guidance: {opted_out:#}"
    );

    std::fs::remove_file(root.join("ripr.toml")).map_err(|error| error.to_string())?;
    // With no `ripr.toml`, a Python marker makes a build without `lang-python`
    // refuse the config, and no row then has an enabled set to report. Perl is
    // the subject here, so the same Perl-and-Rust project runs in every build.
    std::fs::remove_file(root.join("pyproject.toml")).map_err(|error| error.to_string())?;
    // The fixture sits under the checkout's `target/`; a `.git` entry bounds
    // config discovery so this checkout's own `ripr.toml` is not picked up.
    std::fs::create_dir(root.join(".git")).map_err(|error| error.to_string())?;
    let defaulted = perl_row(&doctor_json(&root)?)?;
    assert_eq!(
        defaulted["availability_state"], "detected_not_compiled",
        "{defaulted:#}"
    );
    assert_eq!(defaulted["enabled"], Value::Bool(false), "{defaulted:#}");
    let steps = defaulted["remediation"]
        .as_array()
        .ok_or_else(|| format!("remediation is not an array: {defaulted:#}"))?;
    assert!(
        steps
            .first()
            .and_then(Value::as_str)
            .is_some_and(|step| step.contains("lang-perl")),
        "the first step names the build that carries the adapter: {defaulted:#}"
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}
