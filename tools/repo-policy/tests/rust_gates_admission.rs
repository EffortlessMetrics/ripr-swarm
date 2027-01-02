//! Static contract for the reusable Rust gate's optional admitted-subject inputs.
//! Source-shape only; the Bash body is replayed in `rust_gates_admission_replay.rs`.
//! No hosted run or caller is exercised.

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;
const WORKFLOW: &str = include_str!("../../../.github/workflows/rust-gates.yml");

fn input_block<'a>(name: &str) -> TestResult<&'a str> {
    let marker = format!("\n      {name}:\n");
    let (_, tail) = WORKFLOW.split_once(&marker).ok_or("input exists")?;
    let end = tail.find("\n      ").map_or(tail.len(), |_| {
        tail.match_indices("\n      ")
            .find(|(i, _)| !tail[*i + 7..].starts_with(' '))
            .map_or(tail.len(), |(i, _)| i)
    });
    Ok(&tail[..end])
}

#[test]
fn existing_callers_keep_working_without_admitted_inputs() -> TestResult {
    // Main's caller passes only runner-config; every new input must be optional.
    let profile = input_block("proof-profile")?;
    assert!(profile.contains("required: false"), "{profile}");
    assert!(profile.contains("default: legacy"), "{profile}");
    for name in [
        "head-sha",
        "base-sha",
        "subject-sha",
        "subject-tree",
        "workflow-generation",
        "subject-json",
        "subject-identity",
        "constituent-pr-number",
        "constituent-pr-node-id",
        "constituent-head-sha",
    ] {
        let block = input_block(name)?;
        assert!(block.contains("required: false"), "{name}: {block}");
        assert!(block.contains("default: \"\""), "{name}: {block}");
    }
    Ok(())
}

#[test]
fn admitted_subject_is_verified_before_any_proof_step() -> TestResult {
    let checkout = WORKFLOW
        .find("ref: ${{ inputs.subject-sha || github.sha }}")
        .ok_or("checkout pins the admitted subject")?;
    let verify = WORKFLOW
        .find("- name: Verify admitted integration before proof")
        .ok_or("verification step exists")?;
    let first_gate = WORKFLOW
        .find("kernel flock lease")
        .ok_or("scratch lease comment exists")?;
    assert!(checkout < verify && verify < first_gate);
    let step = &WORKFLOW[verify..first_gate];
    assert!(step.contains("id: admitted"));
    assert!(step.contains("set -euo pipefail"));
    for (var, input) in [
        ("PROFILE", "proof-profile"),
        ("SUBJECT_JSON", "subject-json"),
        ("ADMITTED_HEAD", "head-sha"),
        ("ADMITTED_BASE", "base-sha"),
        ("ADMITTED_MERGE", "subject-sha"),
        ("ADMITTED_TREE", "subject-tree"),
        ("GENERATION", "workflow-generation"),
        ("IDENTITY", "subject-identity"),
        ("PR_ID", "constituent-pr-node-id"),
        ("PR_NUMBER", "constituent-pr-number"),
        ("CONSTITUENT_HEAD", "constituent-head-sha"),
    ] {
        let line = format!("          {var}: ${{{{ inputs.{input} }}}}\n");
        assert!(step.contains(&line), "{var} must map to inputs.{input}");
    }
    // Partial qualification cannot ride the legacy profile.
    assert!(step.contains("Partial qualification cannot use legacy profile"));
    // Qualification binds subject JSON, digest, generation, commit, tree and parents.
    for needle in [
        "GITHUB_WORKFLOW_SHA",
        "sha256sum",
        "git rev-parse 'HEAD^{tree}'",
        "git show -s --format=%P HEAD",
        ".parents == [$base,$head]",
        "Unknown source profile",
    ] {
        assert!(step.contains(needle), "missing {needle}");
    }
    Ok(())
}

/// The steps of one job of the reusable workflow.
fn job<'a>(name: &str) -> TestResult<&'a str> {
    let (_, tail) = WORKFLOW
        .split_once(&format!("\n  {name}:\n"))
        .ok_or("job exists")?;
    let end = tail
        .match_indices("\n  ")
        .find(|(at, _)| !tail[at + 3..].starts_with([' ', '#', '\n']))
        .map_or(tail.len(), |(at, _)| at);
    Ok(&tail[..end])
}

fn admitted_step(job: &str) -> TestResult<&str> {
    let (_, tail) = job
        .split_once("      - name: Verify admitted integration before proof\n")
        .ok_or("verification step exists")?;
    let (step, _) = tail
        .split_once("          esac\n")
        .ok_or("step terminator")?;
    Ok(step)
}

#[test]
fn every_job_verifies_the_same_admitted_subject_before_any_build() -> TestResult {
    // #20606: PR evidence and the Perl library tests run in their own jobs,
    // each behind its own `admitted` step, so the binding must be the same text
    // in every job.
    let (gates, evidence) = (job("rust-gates")?, job("pr-evidence")?);
    let perl = job("perl-lib-tests")?;
    assert_eq!(admitted_step(gates)?, admitted_step(evidence)?);
    assert_eq!(admitted_step(gates)?, admitted_step(perl)?);
    for body in [gates, evidence, perl] {
        let verify = body
            .find("- name: Verify admitted integration before proof")
            .ok_or("verification step exists")?;
        let before = &body[..verify];
        assert_eq!(
            before
                .matches("ref: ${{ inputs.subject-sha || github.sha }}")
                .count(),
            1
        );
        assert!(!before.contains("run:"), "nothing runs before the binding");
    }
    Ok(())
}

#[test]
fn pr_evidence_and_summary_prefer_admitted_identities() -> TestResult {
    let evidence = job("pr-evidence")?;
    assert!(evidence.contains(
        "BASE_SHA: ${{ steps.admitted.outputs.base || github.event.pull_request.base.sha"
    ));
    assert!(evidence.contains(
        "HEAD_SHA: ${{ steps.admitted.outputs.head || github.event.pull_request.head.sha"
    ));
    assert!(!job("rust-gates")?.contains("steps.pr_evidence"));
    assert!(WORKFLOW.contains(
        "BASE_SHA: ${{ steps.admitted.outputs.base || github.event.pull_request.base.sha"
    ));
    assert!(WORKFLOW.contains(
        "HEAD_SHA: ${{ steps.admitted.outputs.head || github.event.pull_request.head.sha"
    ));
    assert!(WORKFLOW.contains("INTEGRATION_TREE: ${{ steps.admitted.outputs.tree }}"));
    Ok(())
}

#[test]
fn main_dropped_nextest_archive_measurement_stays_dropped() {
    // Main removed these steps in #11968; this leaf must not reintroduce them.
    assert!(!WORKFLOW.contains("Measure nextest archive"));
    assert!(!WORKFLOW.contains("nextest archive (measurement)"));
}

#[test]
fn legacy_profile_publishes_no_outputs_and_keeps_main_expressions() -> TestResult {
    // Main's expressions are the fallbacks after the admitted output.
    assert!(WORKFLOW.contains("SUBJECT_HEAD: ${{ steps.admitted.outputs.head || github.event.pull_request.head.sha || github.sha }}"));
    assert!(
        WORKFLOW.contains(
            "|| github.event.pull_request.base.sha || github.event.merge_group.base_sha }}"
        )
    );
    assert!(
        WORKFLOW.contains(
            "|| github.event.pull_request.head.sha || github.event.merge_group.head_sha }}"
        )
    );
    let verify = WORKFLOW
        .find("- name: Verify admitted integration before proof")
        .ok_or("verification step exists")?;
    let step = &WORKFLOW[verify..];
    let step = step.split_once("\n      # #3841").map_or(step, |(s, _)| s);
    // The legacy branch must not write head/base outputs (merge_group would then
    // publish merge_group.head_sha as the summary subject head instead of github.sha).
    let (_, tail) = step
        .split_once("            legacy)\n")
        .ok_or("legacy arm exists")?;
    let (legacy, _) = tail
        .split_once("              ;;")
        .ok_or("legacy arm terminator exists")?;
    assert!(
        legacy.contains("Partial qualification cannot use legacy profile"),
        "legacy arm slice is empty or misparsed: {legacy:?}"
    );
    assert!(
        !legacy.contains("GITHUB_OUTPUT") && !legacy.contains("GITHUB_ENV"),
        "{legacy}"
    );
    // Outside the qualification arm nothing may write outputs or env either.
    let (_, qual_and_after) = step
        .split_once("            qualification)\n")
        .ok_or("qualification arm exists")?;
    let (_, after_esac) = qual_and_after
        .split_once("          esac")
        .ok_or("case terminator exists")?;
    assert!(
        !after_esac.contains("GITHUB_OUTPUT") && !after_esac.contains("GITHUB_ENV"),
        "{after_esac}"
    );
    let (before_legacy, _) = step
        .split_once("            legacy)\n")
        .ok_or("legacy arm")?;
    assert!(!before_legacy.contains("GITHUB_OUTPUT") && !before_legacy.contains("GITHUB_ENV"));
    // The integration lines appear only for an admitted subject.
    assert!(WORKFLOW.contains("[[ -z \"$INTEGRATION_TREE\" ]] || printf"));
    Ok(())
}
