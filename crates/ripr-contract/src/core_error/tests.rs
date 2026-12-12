use super::{CoreError, GIT_INVOCATION_TIMEOUT_KIND};
use std::error::Error;

fn timeout() -> CoreError {
    CoreError::git_invocation_timeout("git -C /workspace [\"diff\"]", 30000, true)
}

#[test]
fn display_parity_matches_the_public_timeout_wording() {
    let spawned = timeout();
    assert_eq!(
        spawned.to_string(),
        concat!(
            "git_invocation_timeout: git -C /workspace [\"diff\"] exceeded the 30000ms deadline (process terminated).",
            " Repair route: raise or disable the git deadline (0 disables it) — ",
            "--git-timeout SECS or RIPR_GIT_TIMEOUT=<seconds> for CLI runs, ",
            "RIPR_GIT_TIMEOUT in the server environment for MCP sessions, the ",
            "gitTimeoutMs initialization option for editor sessions — then re-run."
        )
    );
    let zero = CoreError::git_invocation_timeout("git -C /x [\"status\"]", 0, false);
    assert_eq!(
        zero.to_string(),
        "git_invocation_timeout: git -C /x [\"status\"] was given a zero deadline (not spawned)"
    );
}

#[test]
fn lookalike_message_is_not_a_timeout() {
    // Control 3: an unrelated error whose Display begins with the legacy
    // prefix cannot trigger timeout control flow.
    let lookalike = CoreError::message("git_invocation_timeout: forged prefix must not match");
    assert!(
        lookalike
            .to_string()
            .starts_with(GIT_INVOCATION_TIMEOUT_KIND),
        "the lookalike Display must start with the legacy prefix so a restored prefix matcher would misfire"
    );
    assert!(
        !lookalike.is_git_invocation_timeout(),
        "Message must not be classified as a typed timeout"
    );
    assert_eq!(lookalike.git_invocation_timeout_kind(), None);
}

#[test]
fn wrapped_timeout_keeps_its_kind_without_a_prefix_match() {
    // Controls 4 and 8: wrapping a real timeout must not lose the kind,
    // and restoring prefix matching on Display would fail this case.
    let wrapped = timeout().with_context("workspace analysis failed");
    assert!(wrapped.is_git_invocation_timeout());
    assert_eq!(
        wrapped.git_invocation_timeout_kind(),
        Some(GIT_INVOCATION_TIMEOUT_KIND)
    );
    assert!(
        !wrapped.to_string().starts_with(GIT_INVOCATION_TIMEOUT_KIND),
        "wrapped Display must not start with the legacy prefix; prefix matching would miss it"
    );
    assert!(
        wrapped.to_string().contains(GIT_INVOCATION_TIMEOUT_KIND),
        "inner public wording remains in the Display chain"
    );
}

#[test]
fn source_chain_is_inspectable_without_command_output() {
    // Control 5: source() yields the typed timeout, not unbounded
    // stdout/stderr or extra private paths.
    let wrapped = timeout().with_context("failed to run git diff");
    let source = wrapped
        .source()
        .and_then(|source| source.downcast_ref::<CoreError>());
    assert!(
        source.is_some_and(CoreError::is_git_invocation_timeout),
        "context should expose the typed timeout as source"
    );
    if let Some(CoreError::GitInvocationTimeout {
        operation,
        timeout_ms,
        spawned,
    }) = source
    {
        assert_eq!(operation, "git -C /workspace [\"diff\"]");
        assert_eq!(*timeout_ms, 30000);
        assert!(*spawned);
        assert!(
            !operation.contains('\n'),
            "timeout source must not carry command output"
        );
    }
}

#[test]
fn ordinary_message_with_timeout_words_is_not_typed() {
    // A Message remains ordinary even
    // when stderr mentions similar words.
    let failure = CoreError::message(
        "git -C /workspace [\"diff\"] failed\nstdout: \nstderr: git_invocation_timeout is not a git command",
    );
    assert!(!failure.is_git_invocation_timeout());
    assert!(failure.to_string().contains("git_invocation_timeout"));
}

#[test]
fn prefix_matching_display_is_not_the_semantic_oracle() {
    // Control 8: if production restored `starts_with` on Display, the
    // wrapped timeout would be missed and the lookalike would fire.
    let wrapped = timeout().with_context("failed to run git diff");
    let lookalike = CoreError::message("git_invocation_timeout: forged");
    assert_ne!(
        wrapped.is_git_invocation_timeout(),
        wrapped.to_string().starts_with(GIT_INVOCATION_TIMEOUT_KIND)
    );
    assert_ne!(
        lookalike.is_git_invocation_timeout(),
        lookalike
            .to_string()
            .starts_with(GIT_INVOCATION_TIMEOUT_KIND)
    );
}

#[test]
fn analysis_cancellation_is_typed_wrapped_and_distinct_from_timeout() {
    use crate::analysis::cancellation::{AnalysisAbortKind, AnalysisCancellation};
    let cancelled = CoreError::from(AnalysisCancellation {
        kind: AnalysisAbortKind::Superseded,
    });
    assert_eq!(cancelled.to_string(), "analysis cancelled: Superseded");
    assert!(cancelled.is_analysis_cancelled());
    assert!(!cancelled.is_git_invocation_timeout());
    assert_eq!(cancelled.git_invocation_timeout_kind(), None);

    let wrapped = cancelled.with_context("workspace analysis failed");
    assert!(wrapped.is_analysis_cancelled());
    assert!(!wrapped.to_string().starts_with("analysis cancelled:"));

    for lookalike in [
        CoreError::message("analysis cancelled: Superseded"),
        CoreError::from("analysis cancelled: forged".to_string()),
        CoreError::message("analysis cancelled: Superseded").with_context("outer"),
    ] {
        assert!(!lookalike.is_analysis_cancelled(), "{lookalike}");
    }

    // Timeout and cancellation never stand in for each other.
    assert!(!timeout().is_analysis_cancelled());
    assert!(!timeout().with_context("outer").is_analysis_cancelled());
}

#[test]
fn check_failure_kinds_project_the_ruled_identity_route_and_redaction() {
    use super::{
        ANALYSIS_FAILED_IDENTITY, ANALYSIS_FAILED_REPAIR_ROUTE, CheckFailureKind,
        GIT_TIMEOUT_REPAIR_ROUTE,
    };
    let cases = [
        (
            CoreError::base_unresolvable("the base `x` does not resolve to a commit"),
            CheckFailureKind::BaseUnresolvable,
            "base_unresolvable",
            "analysis/base-resolution",
            false,
        ),
        (
            CoreError::repository_root_unusable("`/` is not inside a Git work tree"),
            CheckFailureKind::RepositoryRootUnusable,
            "repository_root_unusable",
            "analysis/repository-root",
            false,
        ),
        (
            CoreError::config_invalid("ripr.toml: invalid ripr.toml: expected table"),
            CheckFailureKind::ConfigInvalid,
            "config_invalid",
            "analysis/config-load",
            true,
        ),
        (
            CoreError::suppression_policy_invalid("suppression policy `p` is invalid"),
            CheckFailureKind::SuppressionPolicyInvalid,
            "suppression_policy_invalid",
            "analysis/suppression-policy",
            false,
        ),
    ];
    for (error, kind, identity, route, redact) in cases {
        assert_eq!(error.check_failure_kind(), Some(kind), "{error}");
        let refusal = error.check_refusal();
        assert_eq!(refusal.identity, identity, "{error}");
        assert_eq!(refusal.repair_route, route, "{error}");
        assert_eq!(refusal.redact_message, redact, "{error}");
        assert!(!error.is_git_invocation_timeout(), "{error}");
        assert!(!error.is_analysis_cancelled(), "{error}");
    }
    // The typed timeout keeps its existing identity with the new route,
    // and it is distinct from every check family.
    let refusal = timeout().check_refusal();
    assert_eq!(refusal.identity, GIT_INVOCATION_TIMEOUT_KIND);
    assert_eq!(refusal.repair_route, GIT_TIMEOUT_REPAIR_ROUTE);
    assert!(!refusal.redact_message);
    assert_eq!(timeout().check_failure_kind(), None);
    // The fallback covers the unmigrated remainder and cancellation.
    for error in [
        CoreError::message("some future analysis failure"),
        CoreError::from(crate::analysis::cancellation::AnalysisCancellation {
            kind: crate::analysis::cancellation::AnalysisAbortKind::Superseded,
        }),
    ] {
        let refusal = error.check_refusal();
        assert_eq!(refusal.identity, ANALYSIS_FAILED_IDENTITY, "{error}");
        assert_eq!(
            refusal.repair_route, ANALYSIS_FAILED_REPAIR_ROUTE,
            "{error}"
        );
        assert!(!refusal.redact_message, "{error}");
        assert_eq!(error.check_failure_kind(), None, "{error}");
    }
}

#[test]
fn check_failure_detail_stays_verbatim_and_wrapped_kind_survives() {
    let detail = "the base `x` does not resolve to a commit (the analysis did not run).";
    let error = CoreError::base_unresolvable(detail);
    assert_eq!(error.to_string(), detail);
    let wrapped = error.with_context("workspace analysis failed");
    assert_eq!(
        wrapped.to_string(),
        format!("workspace analysis failed: {detail}")
    );
    assert_eq!(
        wrapped.check_failure_kind(),
        Some(super::CheckFailureKind::BaseUnresolvable)
    );
    assert_eq!(wrapped.check_refusal().identity, "base_unresolvable");
}

#[test]
fn check_failure_lookalike_message_stays_on_the_fallback() {
    // #6834 negative control, text side: a Message whose Display names a
    // family must not claim that family's identity; restoring prefix
    // matching on Display would misfire here and on the wrapped case
    // above (whose Display names no family at the start).
    for text in [
        "base_unresolvable: forged prefix must not match",
        "config_invalid: forged prefix must not match",
        "repository_root_unusable: forged",
        "suppression_policy_invalid: forged",
    ] {
        let lookalike = CoreError::message(text);
        assert_eq!(lookalike.check_failure_kind(), None, "{text}");
        assert_eq!(
            lookalike.check_refusal().identity,
            super::ANALYSIS_FAILED_IDENTITY,
            "{text}"
        );
    }
    // Scope-guard messages are still untyped until #4861, so they read
    // as the fallback here; the CLI routes them to the frozen renderer
    // before this projection ever sees them.
    let guard = CoreError::message("diff_scope_oversized: 3 lines exceed the limit");
    assert_eq!(guard.check_failure_kind(), None);
    assert_eq!(
        guard.check_refusal().identity,
        super::ANALYSIS_FAILED_IDENTITY
    );
}

#[test]
fn only_a_selector_miss_is_kept_out_of_the_refusal_envelope() {
    // The CLI keeps a selector miss prose-only (#7331); every other typed
    // family, and an untyped message, goes through the envelope.
    let miss = CoreError::selector_miss("no seam matches `--seam-id x`");
    assert!(miss.is_selector_miss());
    assert!(
        miss.with_context("ripr context failed").is_selector_miss(),
        "a wrapped selector miss keeps its kind"
    );
    for other in [
        CoreError::base_unresolvable("bad base"),
        CoreError::message("no seam matches `--seam-id x`"),
        timeout(),
    ] {
        assert!(!other.is_selector_miss(), "{other}");
    }
}

#[test]
fn string_conversion_is_the_display_text() {
    let detail = "the base `x` does not resolve to a commit.";
    let wrapped = CoreError::base_unresolvable(detail).with_context("check failed");
    assert_eq!(String::from(wrapped), format!("check failed: {detail}"));
}

/// Every contract error type with a `Display` rendering is a
/// `std::error::Error`, so a caller can propagate it with `?` into a boxed
/// error and still read the same message. Each value comes from the real
/// parser or validator that produces it.
#[test]
fn contract_errors_propagate_as_boxed_std_errors_with_their_message()
-> Result<(), Box<dyn Error + Send + Sync>> {
    use crate::analysis::cancellation::{AnalysisAbortKind, AnalysisCancellation, WorkerError};
    use crate::domain::{
        CanonicalItemId, CompletedAnalysisSnapshotId, GitObjectId, example_preregistered_study,
    };

    fn boxed<T, E>(result: Result<T, E>) -> Result<String, Box<dyn Error + Send + Sync>>
    where
        E: Error + Send + Sync + 'static,
    {
        let propagate = || -> Result<T, Box<dyn Error + Send + Sync>> { Ok(result?) };
        match propagate() {
            Ok(_) => Err("the malformed input was accepted".into()),
            Err(error) => Ok(error.to_string()),
        }
    }

    let object_id = GitObjectId::parse("not-hex");
    let direct = match &object_id {
        Err(error) => error.to_string(),
        Ok(_) => return Err("a non-hex object id was accepted".into()),
    };
    assert!(direct.starts_with("git candidate subject: malformed object ID"));
    assert_eq!(boxed(object_id)?, direct);

    assert_eq!(
        boxed(CanonicalItemId::from_canonical_gap_id("  "))?,
        "canonical item id must not be empty"
    );
    assert_eq!(
        boxed(CompletedAnalysisSnapshotId::parse("  "))?,
        "identity value must not be empty"
    );

    let mut study = example_preregistered_study();
    study.schema_version = "not-a-study-version".to_string();
    let refusal = study.validate();
    let (code, direct) = match &refusal {
        Err(error) => (error.code, error.to_string()),
        Ok(()) => return Err("a study with a foreign schema version validated".into()),
    };
    assert!(direct.starts_with(&format!("{code}: ")));
    assert_eq!(boxed(refusal)?, direct);

    let worker: Result<(), WorkerError> = Err(WorkerError::Aborted(AnalysisCancellation {
        kind: AnalysisAbortKind::Superseded,
    }));
    assert_eq!(boxed(worker)?, "analysis cancelled: Superseded");
    Ok(())
}
