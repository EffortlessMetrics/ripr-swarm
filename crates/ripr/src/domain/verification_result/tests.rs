#![cfg(not(ripr_lib_test_skip = "domain"))]
use super::*;
use crate::domain::{
    CancellationPolicy, CommandAuthorityBoundary, CommandCostClass, CommandExecutionMode,
    CommandPlatform, CommandRole, EnvironmentPolicy, ExpectedResultParser, NetworkPolicy,
    StdinPolicy,
};

const HEAD_BEFORE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const HEAD_AFTER: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const ROOT: &str = "root:fixture";
const ZERO_DIGEST: &str = "sha256:0000000000000000000000000000000000000000000000000000000000000000";

fn command_spec() -> CommandSpec {
    CommandSpec {
        schema_version: CommandSpec::SCHEMA_VERSION.to_string(),
        command_id: crate::testing::fixture_command_id("ripr:test:verification"),
        role: CommandRole::Verify,
        execution_mode: CommandExecutionMode::Direct,
        program: "cargo".to_string(),
        args: vec!["test".to_string(), "boundary".to_string()],
        cwd: ".".to_string(),
        env_set: Vec::new(),
        env_passthrough: Vec::new(),
        environment_policy: EnvironmentPolicy::Clean,
        stdin: StdinPolicy::Null,
        timeout_ms: 60_000,
        cancellation: CancellationPolicy::Allowed,
        network_policy: NetworkPolicy::Forbidden,
        expected_result_parser: ExpectedResultParser::ExitCode,
        expected_exit_codes: vec![0],
        expected_writes: Vec::new(),
        cost_class: CommandCostClass::CompileOrTest,
        platforms: vec![CommandPlatform::Windows],
        display: "cargo test boundary".to_string(),
        authority_boundary: CommandAuthorityBoundary::VerificationRouteOnly,
    }
}

fn result(spec: &CommandSpec) -> Result<VerificationExecutionResultV1, String> {
    Ok(VerificationExecutionResultV1 {
        schema_version: VerificationExecutionResultV1::SCHEMA_VERSION.to_string(),
        root_identity: ROOT.to_string(),
        head_before: HEAD_BEFORE.to_string(),
        head_after: HEAD_AFTER.to_string(),
        command_spec_sha256: command_spec_sha256(spec).map_err(|error| error.to_string())?,
        process_disposition: VerificationProcessDispositionV1::Completed,
        exit_status: Some(0),
        stdout_sha256: ZERO_DIGEST.to_string(),
        stderr_sha256: ZERO_DIGEST.to_string(),
        currentness: VerificationCurrentnessV1::Current,
        duration_ms: 0,
        exit_signal: None,
        stdout_bytes: 0,
        stderr_bytes: 0,
        stdout_truncated: false,
        stderr_truncated: false,
        cancellation_requested: false,
    })
}

#[test]
fn wrong_root_and_command_digest_fail_closed() -> Result<(), String> {
    let spec = command_spec();
    let mut wrong_root = result(&spec)?;
    wrong_root.root_identity = "root:other".to_string();
    if !matches!(
        wrong_root.validate_against(&spec, ROOT, HEAD_BEFORE, HEAD_AFTER),
        Err(VerificationExecutionResultValidationError::RootIdentityMismatch { .. })
    ) {
        return Err("wrong repository root was accepted".to_string());
    }

    let mut wrong_digest = result(&spec)?;
    wrong_digest.command_spec_sha256 = ZERO_DIGEST.to_string();
    if !matches!(
        wrong_digest.validate_against(&spec, ROOT, HEAD_BEFORE, HEAD_AFTER),
        Err(VerificationExecutionResultValidationError::CommandSpecDigestMismatch { .. })
    ) {
        return Err("fabricated command-spec digest was accepted".to_string());
    }

    let mut receipt_spec = command_spec();
    receipt_spec.role = CommandRole::Receipt;
    receipt_spec.authority_boundary = CommandAuthorityBoundary::ReceiptRouteOnly;
    if !matches!(
        result(&spec)?.validate_against(&receipt_spec, ROOT, HEAD_BEFORE, HEAD_AFTER),
        Err(VerificationExecutionResultValidationError::NonVerificationCommandRole { .. })
    ) {
        return Err("receipt command was accepted as verification evidence".to_string());
    }
    Ok(())
}

#[test]
fn malformed_commitments_and_heads_fail_closed() -> Result<(), String> {
    let spec = command_spec();
    let mut malformed = result(&spec)?;
    malformed.head_before = format!("{}A", "a".repeat(39));
    if !matches!(
        malformed.validate_against(&spec, ROOT, HEAD_BEFORE, HEAD_AFTER),
        Err(VerificationExecutionResultValidationError::InvalidHead { .. })
    ) {
        return Err("malformed HEAD was accepted".to_string());
    }

    let mut malformed_output = result(&spec)?;
    malformed_output.stdout_sha256 = "sha256:UPPER".to_string();
    if !matches!(
        malformed_output.validate_against(&spec, ROOT, HEAD_BEFORE, HEAD_AFTER),
        Err(VerificationExecutionResultValidationError::InvalidSha256 { .. })
    ) {
        return Err("malformed output commitment was accepted".to_string());
    }
    Ok(())
}

#[test]
fn impossible_process_and_currentness_states_fail_closed() -> Result<(), String> {
    let spec = command_spec();
    let mut missing_status = result(&spec)?;
    missing_status.exit_status = None;
    if !matches!(
        missing_status.validate_against(&spec, ROOT, HEAD_BEFORE, HEAD_AFTER),
        Err(VerificationExecutionResultValidationError::MissingExitStatus)
    ) {
        return Err("completed result without exit status was accepted".to_string());
    }

    let mut timed_out_status = result(&spec)?;
    timed_out_status.process_disposition = VerificationProcessDispositionV1::TimedOut;
    if !matches!(
        timed_out_status.validate_against(&spec, ROOT, HEAD_BEFORE, HEAD_AFTER),
        Err(VerificationExecutionResultValidationError::UnexpectedExitStatus)
    ) {
        return Err("timed-out result with exit status was accepted".to_string());
    }

    let mut changed_head = result(&spec)?;
    changed_head.head_after = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string();
    if !matches!(
        changed_head.validate_against(
            &spec,
            ROOT,
            HEAD_BEFORE,
            "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        ),
        Err(VerificationExecutionResultValidationError::CurrentnessHeadMismatch { .. })
    ) {
        return Err("current result with changed HEAD was accepted".to_string());
    }

    let mut unavailable = result(&spec)?;
    unavailable.currentness = VerificationCurrentnessV1::Unavailable;
    if !matches!(
        unavailable.validate_against(&spec, ROOT, HEAD_BEFORE, HEAD_AFTER),
        Err(VerificationExecutionResultValidationError::CurrentnessUnavailable)
    ) {
        return Err("unavailable currentness was accepted as validated".to_string());
    }
    Ok(())
}

#[test]
fn command_spec_digest_is_pinned_to_serialized_field_order() -> Result<(), String> {
    let digest = command_spec_sha256(&command_spec()).map_err(|error| error.to_string())?;
    if digest != "sha256:29edcc48f135caecd412a54f6e83c46c7d3e84577f8f7560767d5eae1a12a984" {
        return Err(format!("unexpected command-spec digest: {digest}"));
    }
    Ok(())
}

#[test]
fn command_spec_digest_ignores_display_but_covers_typed_route() -> Result<(), String> {
    let spec = command_spec();
    let base = command_spec_sha256(&spec).map_err(|error| error.to_string())?;

    let mut relabeled = spec.clone();
    relabeled.display = "cargo test boundary # /other/checkout".to_string();
    let relabeled = command_spec_sha256(&relabeled).map_err(|error| error.to_string())?;
    if relabeled != base {
        return Err("a display-only change moved the command identity".to_string());
    }

    let mut reargued = spec.clone();
    reargued.args.push("--exact".to_string());
    let mut recwd = spec.clone();
    recwd.cwd = "crates".to_string();
    let mut rewritten = spec;
    rewritten.network_policy = NetworkPolicy::Unrestricted;
    for (label, changed) in [("args", reargued), ("cwd", recwd), ("policy", rewritten)] {
        let digest = command_spec_sha256(&changed).map_err(|error| error.to_string())?;
        if digest == base {
            return Err(format!("a {label} change kept the command identity"));
        }
    }
    Ok(())
}

const OTHER_HEAD: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

type Refusal = VerificationExecutionResultValidationError;

/// Validate against the fixture context every unedited result is bound to.
fn check(result: &VerificationExecutionResultV1, spec: &CommandSpec) -> Result<(), Refusal> {
    result.validate_against(spec, ROOT, HEAD_BEFORE, HEAD_AFTER)
}

#[test]
fn a_completed_result_is_accepted_whatever_its_exit_status() -> Result<(), String> {
    let spec = command_spec();
    assert_eq!(check(&result(&spec)?, &spec), Ok(()));

    // A failing command is still a well-formed observation: the result
    // records the process, it does not judge it.
    let mut failed = result(&spec)?;
    failed.exit_status = Some(101);
    assert_eq!(check(&failed, &spec), Ok(()));

    let mut dirty = result(&spec)?;
    dirty.currentness = VerificationCurrentnessV1::DirtyWorktree;
    assert_eq!(check(&dirty, &spec), Ok(()));
    Ok(())
}

#[test]
fn every_non_completed_disposition_is_accepted_only_without_an_exit_status() -> Result<(), String> {
    let spec = command_spec();
    for disposition in [
        VerificationProcessDispositionV1::FailedToStart,
        VerificationProcessDispositionV1::Cancelled,
        VerificationProcessDispositionV1::TimedOut,
        VerificationProcessDispositionV1::OutputLimitExceeded,
    ] {
        let mut with_status = result(&spec)?;
        with_status.process_disposition = disposition;
        assert_eq!(
            check(&with_status, &spec),
            Err(Refusal::UnexpectedExitStatus),
            "{disposition:?} carried an exit status"
        );

        let mut without_status = with_status;
        without_status.exit_status = None;
        assert_eq!(
            check(&without_status, &spec),
            Ok(()),
            "{disposition:?} without an exit status"
        );
    }
    Ok(())
}

#[test]
fn a_head_that_moved_during_the_run_is_accepted_only_as_historical() -> Result<(), String> {
    let spec = command_spec();
    let moved = |currentness| -> Result<Result<(), Refusal>, String> {
        let mut moved = result(&spec)?;
        moved.head_after = OTHER_HEAD.to_string();
        moved.currentness = currentness;
        Ok(moved.validate_against(&spec, ROOT, HEAD_BEFORE, OTHER_HEAD))
    };
    let head_moved = Err(Refusal::CurrentnessHeadMismatch {
        before: HEAD_BEFORE.to_string(),
        after: OTHER_HEAD.to_string(),
    });

    assert_eq!(moved(VerificationCurrentnessV1::Current)?, head_moved);
    assert_eq!(moved(VerificationCurrentnessV1::DirtyWorktree)?, head_moved);
    assert_eq!(
        moved(VerificationCurrentnessV1::HistoricalNoncurrent)?,
        Ok(())
    );
    // Unavailable currentness is refused as itself, not as a moved head.
    assert_eq!(
        moved(VerificationCurrentnessV1::Unavailable)?,
        Err(Refusal::CurrentnessUnavailable)
    );
    Ok(())
}

#[test]
fn an_unsupported_schema_version_is_refused_before_any_field_is_read() -> Result<(), String> {
    let spec = command_spec();
    let mut future = result(&spec)?;
    future.schema_version = "2".to_string();
    // A second defect must not displace the version refusal: a consumer
    // cannot interpret the other fields of a schema it does not know.
    future.root_identity = String::new();
    assert_eq!(
        check(&future, &spec),
        Err(Refusal::InvalidSchemaVersion("2".to_string()))
    );
    Ok(())
}

#[test]
fn a_blank_identity_or_commitment_is_refused_under_its_own_field_name() -> Result<(), String> {
    let spec = command_spec();
    type Blank = fn(&mut VerificationExecutionResultV1);
    let cases: [(&str, Blank); 4] = [
        ("root_identity", |result| {
            result.root_identity = "  ".to_string();
        }),
        ("command_spec_sha256", |result| {
            result.command_spec_sha256 = String::new();
        }),
        ("stdout_sha256", |result| {
            result.stdout_sha256 = String::new();
        }),
        ("stderr_sha256", |result| {
            result.stderr_sha256 = "\t".to_string();
        }),
    ];
    for (field, blank) in cases {
        let mut blanked = result(&spec)?;
        blank(&mut blanked);
        assert_eq!(check(&blanked, &spec), Err(Refusal::EmptyField(field)));
    }

    // The producer's own context is held to the same rule.
    assert_eq!(
        result(&spec)?.validate_against(&spec, " ", HEAD_BEFORE, HEAD_AFTER),
        Err(Refusal::EmptyField("expected_root_identity"))
    );
    Ok(())
}

#[test]
fn a_head_that_is_not_a_full_lowercase_sha_is_refused_on_either_side() -> Result<(), String> {
    let spec = command_spec();
    let short = "a".repeat(39);
    let long = "a".repeat(41);
    let not_hex = format!("{}g", "a".repeat(39));

    let mut short_before = result(&spec)?;
    short_before.head_before = short.clone();
    assert_eq!(
        check(&short_before, &spec),
        Err(Refusal::InvalidHead {
            field: "head_before",
            value: short.clone(),
        })
    );

    for value in [&long, &not_hex, &"HEAD".to_string()] {
        let mut bad_after = result(&spec)?;
        bad_after.head_after = value.clone();
        assert_eq!(
            check(&bad_after, &spec),
            Err(Refusal::InvalidHead {
                field: "head_after",
                value: value.clone(),
            })
        );
    }

    // An abbreviated or symbolic expectation cannot bind an exact head.
    assert_eq!(
        result(&spec)?.validate_against(&spec, ROOT, "HEAD", HEAD_AFTER),
        Err(Refusal::InvalidHead {
            field: "expected_head_before",
            value: "HEAD".to_string(),
        })
    );
    assert_eq!(
        result(&spec)?.validate_against(&spec, ROOT, HEAD_BEFORE, &short),
        Err(Refusal::InvalidHead {
            field: "expected_head_after",
            value: short,
        })
    );
    Ok(())
}

#[test]
fn a_commitment_that_is_not_a_prefixed_lowercase_sha256_is_refused() -> Result<(), String> {
    let spec = command_spec();
    let hex = "0".repeat(64);
    let malformed = [
        hex.clone(),
        format!("sha256:{}", "0".repeat(63)),
        format!("sha256:{}", "0".repeat(65)),
        format!("sha256:{}", "A".repeat(64)),
        format!("sha256:{}z", "0".repeat(63)),
        format!("sha512:{hex}"),
        format!(" sha256:{hex}"),
    ];
    type Set = fn(&mut VerificationExecutionResultV1, String);
    let fields: [(&str, Set); 3] = [
        ("command_spec_sha256", |result, value| {
            result.command_spec_sha256 = value;
        }),
        ("stdout_sha256", |result, value| {
            result.stdout_sha256 = value;
        }),
        ("stderr_sha256", |result, value| {
            result.stderr_sha256 = value;
        }),
    ];
    for (field, set) in fields {
        for value in &malformed {
            let mut bad = result(&spec)?;
            set(&mut bad, value.clone());
            assert_eq!(
                check(&bad, &spec),
                Err(Refusal::InvalidSha256 {
                    field,
                    value: value.clone(),
                })
            );
        }
    }
    Ok(())
}

#[test]
fn a_result_for_another_head_is_refused_naming_the_side_that_differs() -> Result<(), String> {
    let spec = command_spec();
    assert_eq!(
        result(&spec)?.validate_against(&spec, ROOT, OTHER_HEAD, HEAD_AFTER),
        Err(Refusal::HeadMismatch {
            field: "head_before",
            expected: OTHER_HEAD.to_string(),
            actual: HEAD_BEFORE.to_string(),
        })
    );
    assert_eq!(
        result(&spec)?.validate_against(&spec, ROOT, HEAD_BEFORE, OTHER_HEAD),
        Err(Refusal::HeadMismatch {
            field: "head_after",
            expected: OTHER_HEAD.to_string(),
            actual: HEAD_AFTER.to_string(),
        })
    );
    Ok(())
}

#[test]
fn only_a_verify_command_on_the_verification_route_binds_a_result() -> Result<(), String> {
    let verify = command_spec();
    let other_routes = [
        (
            CommandRole::Receipt,
            CommandAuthorityBoundary::ReceiptRouteOnly,
        ),
        (
            CommandRole::Regeneration,
            CommandAuthorityBoundary::RegenerationRouteOnly,
        ),
        (
            CommandRole::Inspection,
            CommandAuthorityBoundary::InspectionRouteOnly,
        ),
        (
            CommandRole::TargetedRerun,
            CommandAuthorityBoundary::TargetedRerunRouteOnly,
        ),
        (
            CommandRole::RepairStart,
            CommandAuthorityBoundary::RepairStartRouteOnly,
        ),
    ];
    for (role, authority_boundary) in other_routes {
        let mut spec = command_spec();
        spec.role = role;
        spec.authority_boundary = authority_boundary;
        // Bound to this spec's own digest, so the role is the only defect.
        assert_eq!(
            check(&result(&spec)?, &spec),
            Err(Refusal::NonVerificationCommandRole {
                role,
                authority_boundary,
            })
        );
    }

    // A verify role claiming another route's authority is not a valid
    // command at all, so it is refused before the role is considered.
    let mut mismatched = command_spec();
    mismatched.authority_boundary = CommandAuthorityBoundary::ReceiptRouteOnly;
    assert_eq!(
        check(&result(&verify)?, &mismatched),
        Err(Refusal::CommandSpecInvalid(
            "authority boundary does not match command role".to_string()
        ))
    );
    Ok(())
}

#[test]
fn an_invalid_command_spec_is_refused_with_the_spec_error() -> Result<(), String> {
    let verify = command_spec();
    let mut unbounded = command_spec();
    unbounded.timeout_ms = 0;
    let refusal = check(&result(&verify)?, &unbounded);
    assert!(
        matches!(&refusal, Err(Refusal::CommandSpecInvalid(reason)) if reason.contains("timeout")),
        "got {refusal:?}"
    );
    Ok(())
}

#[test]
fn refusal_messages_name_the_field_and_the_offending_value() {
    let cases = [
        (
            Refusal::EmptyField("stdout_sha256"),
            "stdout_sha256 must not be empty",
        ),
        (
            Refusal::InvalidHead {
                field: "head_after",
                value: "HEAD".to_string(),
            },
            "head_after must be a full 40-character Git SHA, got \"HEAD\"",
        ),
        (
            Refusal::InvalidSha256 {
                field: "stderr_sha256",
                value: "sha256:UPPER".to_string(),
            },
            "stderr_sha256 must be sha256:<64 lowercase hex>, got \"sha256:UPPER\"",
        ),
        (
            Refusal::HeadMismatch {
                field: "head_before",
                expected: HEAD_BEFORE.to_string(),
                actual: OTHER_HEAD.to_string(),
            },
            "verification result head_before mismatch: expected \
                 \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\", got \
                 \"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\"",
        ),
        (
            Refusal::RootIdentityMismatch {
                expected: ROOT.to_string(),
                actual: "root:other".to_string(),
            },
            "verification result root identity mismatch: expected \"root:fixture\", got \
                 \"root:other\"",
        ),
        (
            Refusal::CurrentnessHeadMismatch {
                before: HEAD_BEFORE.to_string(),
                after: OTHER_HEAD.to_string(),
            },
            "current verification result changed HEAD during execution: before \
                 aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa, after \
                 bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        ),
        (
            Refusal::NonVerificationCommandRole {
                role: CommandRole::Receipt,
                authority_boundary: CommandAuthorityBoundary::ReceiptRouteOnly,
            },
            "verification result requires a verify command with verification_route_only, \
                 got role Receipt and authority ReceiptRouteOnly",
        ),
    ];
    for (refusal, message) in cases {
        assert_eq!(refusal.to_string(), message);
    }
}
