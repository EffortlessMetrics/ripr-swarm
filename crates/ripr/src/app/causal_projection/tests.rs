#![cfg(not(ripr_lib_test_skip = "app"))]
use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

const BASE: &str = "1111111111111111111111111111111111111111";
const HEAD: &str = "2222222222222222222222222222222222222222";

fn current_subject() -> CausalDeltaSubject {
    CausalDeltaSubject::new(HEAD, Some(BASE.to_string()))
}

#[test]
fn loads_typed_delta_and_preserves_incomplete_coverage() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-causal-projection-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| format!("clock before epoch: {error}"))?
            .as_nanos()
    ));
    let path = root.join(DEFAULT_CANONICAL_DELTA);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("create fixture: {error}"))?;
    }
    fs::write(
        &path,
        r#"{
              "schema_version":"0.1",
              "base":{"revision":"main","commit":"1111111111111111111111111111111111111111"},
              "head":{"revision":"HEAD","commit":"2222222222222222222222222222222222222222"},
              "coverage":{"base_items":1,"head_items":1,"matched_items":1,"ambiguous_items":0,"unknown_items":1},
              "deltas":[{
                "canonical_gap_id":"gap:a",
                "delta_attribution":"comparison_unknown",
                "base_state":null,
                "head_state":null,
                "attribution_basis":["identity_ambiguous"],
                "comparison_confidence":"unknown"
              }]
            }"#,
    )
    .map_err(|error| format!("write fixture: {error}"))?;
    let artifact = CausalDeltaArtifact::load(&root, Some(&current_subject()))?
        .loaded()
        .ok_or("expected artifact")?;
    if artifact.coverage.complete || !artifact.coverage.low_coverage_disclosed {
        return Err("incomplete coverage was not disclosed".to_string());
    }
    let mut object = Map::new();
    artifact.insert_delta_fields(&mut object, Some("gap:a"));
    if object.get("delta_attribution") != Some(&json!("comparison_unknown")) {
        return Err("typed attribution was not projected".to_string());
    }
    if artifact.delta_for(Some("src/example.rs:42")).is_some() {
        return Err("causal projection matched a non-canonical identity".to_string());
    }
    fs::remove_dir_all(&root).map_err(|error| format!("remove fixture: {error}"))?;
    Ok(())
}

#[test]
fn missing_artifact_is_optional_context() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-causal-projection-missing-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| format!("clock before epoch: {error}"))?
            .as_nanos()
    ));
    if CausalDeltaArtifact::load(&root, Some(&current_subject()))? != CanonicalDeltaLoad::Absent {
        return Err("missing artifact unexpectedly loaded".to_string());
    }
    Ok(())
}

#[test]
fn invalid_artifact_names_the_producer_and_optional_file() -> Result<(), Box<dyn std::error::Error>>
{
    let root = tempfile::tempdir()?;
    let dir = root.path().join("target/ripr/pr");
    fs::create_dir_all(&dir)?;
    let path = dir.join("canonical-delta.json");
    for (input, reason) in [
        ("{", "parse canonical delta failed"),
        ("{}", "canonical delta missing schema_version"),
        (r#"{"schema_version":"9"}"#, "this ripr reads `0.1`"),
        // No payload and no subject: still malformed, not merely stale.
        (
            r#"{"schema_version":"0.1"}"#,
            "canonical delta missing coverage",
        ),
    ] {
        fs::write(&path, input)?;
        let (artifact, warning) = CausalDeltaArtifact::load_optional(root.path(), None);
        assert!(artifact.is_none());
        let warning = warning.ok_or("expected a warning for an invalid artifact")?;
        assert!(warning.contains(reason), "{warning}");
        assert!(
            warning.contains("In the ripr source repository"),
            "{warning}"
        );
        assert!(warning.contains("`cargo xtask ripr-pr`"), "{warning}");
        assert!(
            warning.contains("`ripr pr-evidence --canonical-delta`"),
            "{warning}"
        );
        assert!(!warning.contains("ripr check"), "{warning}");
        assert!(
            warning.contains(
                "To omit the causal projection, remove `target/ripr/pr/canonical-delta.json`"
            ),
            "{warning}"
        );
    }
    fs::remove_file(path)?;
    assert_eq!(
        CausalDeltaArtifact::load_optional(root.path(), None),
        (None, None)
    );
    Ok(())
}

/// The producer (`xtask ripr-pr`) withholds a snapshot that repeats a gap
/// id (#12727); this keeps the consumer's matching refusal in force, so
/// neither side can admit what the other rejects.
#[test]
fn duplicate_canonical_gap_ids_are_rejected() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-causal-projection-duplicate-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| format!("clock before epoch: {error}"))?
            .as_nanos()
    ));
    let path = root.join(DEFAULT_CANONICAL_DELTA);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("create fixture: {error}"))?;
    }
    let row = r#"{
              "canonical_gap_id":"gap:a",
              "delta_attribution":"resolved_by_change",
              "base_state":null,
              "head_state":null,
              "attribution_basis":[],
              "comparison_confidence":"high"
            }"#;
    fs::write(
        &path,
        format!(
            r#"{{"schema_version":"0.1","base":{{"commit":"{BASE}"}},"head":{{"commit":"{HEAD}"}},"coverage":{{"base_items":2,"head_items":1,"matched_items":1,"ambiguous_items":0,"unknown_items":0}},"deltas":[{row},{row}]}}"#
        ),
    )
    .map_err(|error| format!("write fixture: {error}"))?;
    let result = CausalDeltaArtifact::load(&root, Some(&current_subject()));
    fs::remove_dir_all(&root).map_err(|error| format!("remove fixture: {error}"))?;
    match result {
        Err(message) if message.contains("duplicate canonical_gap_id") => Ok(()),
        Err(message) => Err(format!("unexpected refusal: {message}")),
        Ok(_) => Err("duplicate canonical_gap_id was admitted".to_string()),
    }
}

/// Plant a complete, well-formed delta recording `base`/`head` commits
/// (either omitted when `None`) and return its root.
fn plant_identified_delta(
    label: &str,
    base: Option<&str>,
    head: Option<&str>,
) -> Result<std::path::PathBuf, String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-causal-projection-{label}-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| format!("clock before epoch: {error}"))?
            .as_nanos()
    ));
    let path = root.join(DEFAULT_CANONICAL_DELTA);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("create fixture: {error}"))?;
    }
    let side = |commit: Option<&str>| match commit {
        Some(commit) => json!({"revision": "spelled", "commit": commit}),
        None => json!({"revision": "spelled"}),
    };
    let value = json!({
        "schema_version": "0.1",
        "base": side(base),
        "head": side(head),
        "coverage": {"base_items": 0, "head_items": 0, "matched_items": 0,
                     "ambiguous_items": 0, "unknown_items": 0, "complete": true},
        "deltas": [],
    });
    fs::write(&path, value.to_string()).map_err(|error| format!("write fixture: {error}"))?;
    Ok(root)
}

fn expect_not_applicable(
    load: CanonicalDeltaLoad<CausalDeltaArtifact>,
    needles: &[&str],
) -> Result<(), String> {
    match load {
        CanonicalDeltaLoad::NotApplicable(reason) => {
            for needle in needles {
                if !reason.contains(needle) {
                    return Err(format!("reason must name `{needle}`: {reason}"));
                }
            }
            Ok(())
        }
        other => Err(format!("a stale artifact must not apply: {other:?}")),
    }
}

/// #18061: a delta written for another head is ignored, and the notice
/// names both identities so the reader can see why.
#[test]
fn artifact_for_another_head_is_not_applicable() -> Result<(), String> {
    let other_head = "3333333333333333333333333333333333333333";
    let root = plant_identified_delta("stale-head", Some(BASE), Some(other_head))?;
    let load = CausalDeltaArtifact::load(&root, Some(&current_subject()));
    let head_only = CausalDeltaArtifact::load(&root, Some(&CausalDeltaSubject::new(HEAD, None)));
    fs::remove_dir_all(&root).map_err(|error| format!("remove fixture: {error}"))?;
    // The repair names this run's base: the bare command compares against
    // the default base and its output would be ignored again.
    let repair = format!("`ripr pr-evidence --canonical-delta --base {BASE} --head {HEAD}`");
    expect_not_applicable(load?, &[other_head, HEAD, "ignored:", &repair])?;
    match head_only? {
        CanonicalDeltaLoad::NotApplicable(reason)
            if reason.contains("`ripr pr-evidence --canonical-delta` (add `--base <rev>`")
                && !reason.contains(&format!("--base {BASE}")) =>
        {
            Ok(())
        }
        other => Err(format!(
            "a head-only run keeps the short repair command: {other:?}"
        )),
    }
}

/// Same head, older base: attribution against another base is not this
/// run's comparison, so a consumer that names its base refuses it.
#[test]
fn artifact_for_another_base_is_not_applicable_to_a_based_run() -> Result<(), String> {
    let other_base = "4444444444444444444444444444444444444444";
    let root = plant_identified_delta("stale-base", Some(other_base), Some(HEAD))?;
    let based = CausalDeltaArtifact::load(&root, Some(&current_subject()));
    // A consumer with no base of its own binds the head only.
    let head_only = CausalDeltaArtifact::load(&root, Some(&CausalDeltaSubject::new(HEAD, None)));
    fs::remove_dir_all(&root).map_err(|error| format!("remove fixture: {error}"))?;
    expect_not_applicable(based?, &[other_base, BASE])?;
    match head_only? {
        CanonicalDeltaLoad::Loaded(_) => Ok(()),
        other => Err(format!(
            "head-only subject must accept a matching head: {other:?}"
        )),
    }
}

/// An artifact that records no commits (written before #18061, or hand
/// planted as in the issue's repro) never applies.
#[test]
fn artifact_without_recorded_commits_is_not_applicable() -> Result<(), String> {
    let root = plant_identified_delta("no-commits", None, None)?;
    let load = CausalDeltaArtifact::load(&root, Some(&current_subject()));
    fs::remove_dir_all(&root).map_err(|error| format!("remove fixture: {error}"))?;
    expect_not_applicable(load?, &["no head commit"])
}

/// A run whose own identity is unknown (no Git checkout, unresolved
/// revision) cannot bind the artifact, so it is not applied.
#[test]
fn run_without_a_resolved_subject_applies_no_artifact() -> Result<(), String> {
    let root = plant_identified_delta("no-subject", Some(BASE), Some(HEAD))?;
    let load = CausalDeltaArtifact::load(&root, None);
    let (projection, notice) = CausalDeltaArtifact::load_optional(&root, None);
    fs::remove_dir_all(&root).map_err(|error| format!("remove fixture: {error}"))?;
    expect_not_applicable(load?, &["could not be resolved"])?;
    if projection.is_some() || notice.is_none() {
        return Err("load_optional must disclose, not apply, an unbound artifact".to_string());
    }
    Ok(())
}

/// Positive control for the subject probe: a fresh checkout resolves its HEAD
/// and the base revision it names; an unknown revision leaves the subject
/// unknown, and so does a directory outside any checkout.
#[test]
fn subject_resolution_reads_the_checkout() -> Result<(), String> {
    let repo = std::env::temp_dir().join(format!(
        "ripr-causal-subject-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| format!("clock before epoch: {error}"))?
            .as_nanos()
    ));
    fs::create_dir_all(&repo).map_err(|error| format!("create fixture: {error}"))?;
    // The repo's cargo config points TMPDIR inside the source checkout, so
    // discovery would climb into it. An invalid gitfile stops discovery
    // here and keeps the non-checkout probe hermetic.
    let gitfile = repo.join(".git");
    fs::write(&gitfile, "not a gitfile").map_err(|error| format!("write gitfile: {error}"))?;
    let outside = CausalDeltaSubject::checkout_head(&repo);
    fs::remove_file(&gitfile).map_err(|error| format!("remove gitfile: {error}"))?;
    // The fixture writes through the isolated helper, which drops all four inherited
    // repository selectors, so a hook-exported `GIT_DIR` cannot redirect
    // this `init`/`commit` into another repository.
    let git = |args: &[&str]| -> Result<(), String> {
        let output = crate::git::run_git_output_with_deadline_and_limit_isolated(
            &repo,
            args,
            std::time::Duration::from_secs(60),
            64 * 1024,
        )
        .map_err(|error| error.to_string())?;
        if output.status.success() {
            Ok(())
        } else {
            Err(format!(
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            ))
        }
    };
    git(&["init", "--quiet"])?;
    git(&[
        "-c",
        "user.name=ripr",
        "-c",
        "user.email=ripr@example.invalid",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "--quiet",
        "--allow-empty",
        "-m",
        "fixture",
    ])?;
    let head = CausalDeltaSubject::checkout_head(&repo);
    let resolved = CausalDeltaSubject::resolve(&repo, "HEAD", "HEAD");
    let unresolved = CausalDeltaSubject::resolve(&repo, "refs/heads/ripr-no-such-branch", "HEAD");
    fs::remove_dir_all(&repo).map_err(|error| format!("remove fixture: {error}"))?;

    if outside.is_some() {
        return Err(format!("a non-checkout must have no subject: {outside:?}"));
    }
    let head = head.ok_or("checkout HEAD must resolve")?;
    if head.base_commit.is_some() || head.head_commit.len() < 40 {
        return Err(format!("unexpected checkout subject: {head:?}"));
    }
    let resolved = resolved.ok_or("HEAD..HEAD must resolve")?;
    if resolved.base_commit.as_deref() != Some(head.head_commit.as_str()) {
        return Err(format!("base must resolve to a commit: {resolved:?}"));
    }
    if unresolved.is_some() {
        return Err("an unresolved base must leave the subject unknown".to_string());
    }
    Ok(())
}
