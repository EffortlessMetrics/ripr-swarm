#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::verification_plan"))]
use super::*;
use crate::analysis::verification_plan::snapshot_binding::model::{
    RepositorySnapshotEnvelopeRefV2, SharedAcquisitionReceiptRefV1, SubjectCapturePolicyV1,
    TaggedSubjectIdentitiesV1, VerificationSourceSubjectKindV2,
};

fn digest(byte: u8) -> Result<VerifiedContentDigest, String> {
    VerifiedContentDigest::from_hex(&format!("{byte:064x}"))
}

fn sample_requested(
    kind: VerificationSourceSubjectKindV2,
) -> Result<RequestedVerificationSubjectV1, String> {
    Ok(RequestedVerificationSubjectV1 {
        envelope: RepositorySnapshotEnvelopeRefV2::new(digest(1)?),
        subject_kind: kind,
        identities: TaggedSubjectIdentitiesV1 {
            repository: "repo:alpha".to_string(),
            commit: Some("c1".to_string()),
            tree: Some("t1".to_string()),
            base: Some("b1".to_string()),
            head: Some("h1".to_string()),
            index: None,
            worktree: None,
            overlay_set: None,
            overlay_base: None,
            captured_external: None,
            staged_deletions: Vec::new(),
            extra: Default::default(),
        },
        selected_closure_digest: digest(2)?,
        closure_complete: true,
        decision_bearing_inputs_digest: digest(3)?,
        resource_configuration_digest: Some(digest(4)?),
        policy: SubjectCapturePolicyV1 {
            include_untracked_when_selected: true,
            include_ignored_when_selected: false,
            admit_symlinks: false,
            admit_submodules: false,
        },
        limitations: Vec::new(),
        unsupported_entries: Vec::new(),
    })
}

fn sample_prepared(
    kind: VerificationSourceSubjectKindV2,
) -> Result<PreparedVerificationSubjectRefV1, String> {
    Ok(PreparedVerificationSubjectRefV1 {
        envelope: RepositorySnapshotEnvelopeRefV2::new(digest(1)?),
        acquisition_receipt: SharedAcquisitionReceiptRefV1 {
            receipt_digest: digest(9)?,
        },
        subject_kind: kind,
        identities: TaggedSubjectIdentitiesV1 {
            repository: "repo:alpha".to_string(),
            commit: Some("c1".to_string()),
            tree: Some("t1".to_string()),
            base: Some("b1".to_string()),
            head: Some("h1".to_string()),
            index: None,
            worktree: None,
            overlay_set: None,
            overlay_base: None,
            captured_external: None,
            staged_deletions: Vec::new(),
            extra: Default::default(),
        },
        portable_content: super::super::model::PortableSourceContentIdentityV1 {
            content_digest: digest(5)?,
            inventory_digest: digest(6)?,
        },
        selected_closure_digest: digest(2)?,
        closure_complete: true,
        decision_bearing_inputs_digest: digest(3)?,
        resource_configuration_digest: Some(digest(4)?),
        prepared_root: super::super::model::PreparedRootMetadataV1 {
            concrete_read_root: "/tmp/prepared-root".to_string(),
        },
        completeness: SubjectCompleteness::Complete,
        policy: SubjectCapturePolicyV1 {
            include_untracked_when_selected: true,
            include_ignored_when_selected: false,
            admit_symlinks: false,
            admit_submodules: false,
        },
        limitations: Vec::new(),
        unsupported_entries: Vec::new(),
    })
}

#[test]
fn committed_pair_is_compatible() -> Result<(), String> {
    let requested = sample_requested(VerificationSourceSubjectKindV2::CommittedHead)?;
    let prepared = sample_prepared(VerificationSourceSubjectKindV2::CommittedHead)?;
    match requested_prepared_compatibility(&requested, &prepared) {
        VerificationSnapshotCompatibilityV1::Compatible { .. } => Ok(()),
        other => Err(format!("expected compatible pair, got {other:?}")),
    }
}

#[test]
fn dirty_worktree_rejects_committed_request() -> Result<(), String> {
    let requested = sample_requested(VerificationSourceSubjectKindV2::CommittedHead)?;
    let mut prepared = sample_prepared(VerificationSourceSubjectKindV2::CommittedHead)?;
    prepared.identities.worktree = Some("dirty-wt".to_string());
    match requested_prepared_compatibility(&requested, &prepared) {
        VerificationSnapshotCompatibilityV1::Incompatible {
            first_mismatch_axis: CompatibilityMismatchAxis::CommittedVsDirtyWorktree,
            ..
        } => Ok(()),
        other => Err(format!("expected dirty-worktree rejection, got {other:?}")),
    }
}

#[test]
fn capture_policy_mismatch_is_incompatible() -> Result<(), String> {
    let requested = sample_requested(VerificationSourceSubjectKindV2::CommittedHead)?;
    let mut prepared = sample_prepared(VerificationSourceSubjectKindV2::CommittedHead)?;
    prepared.policy.include_untracked_when_selected = false;
    match requested_prepared_compatibility(&requested, &prepared) {
        VerificationSnapshotCompatibilityV1::Incompatible {
            first_mismatch_axis: CompatibilityMismatchAxis::SelectedClosure,
            ..
        } => Ok(()),
        other => Err(format!("expected policy mismatch rejection, got {other:?}")),
    }
}

#[test]
fn captured_external_original_path_mismatch_is_incompatible() -> Result<(), String> {
    let mut requested = sample_requested(VerificationSourceSubjectKindV2::CapturedExternal)?;
    let mut prepared = sample_prepared(VerificationSourceSubjectKindV2::CapturedExternal)?;
    requested
        .identities
        .extra
        .insert("original_path".to_string(), "/data/a".to_string());
    prepared
        .identities
        .extra
        .insert("original_path".to_string(), "/data/b".to_string());
    match requested_prepared_compatibility(&requested, &prepared) {
        VerificationSnapshotCompatibilityV1::Incompatible {
            first_mismatch_axis: CompatibilityMismatchAxis::CapturedExternalIdentity,
            ..
        } => Ok(()),
        other => Err(format!("expected extra identity rejection, got {other:?}")),
    }
}

#[test]
fn unsupported_inventory_contents_change_binding_identity() -> Result<(), String> {
    let plan = VerificationPlanBindingRefV1 {
        plan_id: "plan".to_string(),
        plan_digest: digest(7)?,
        declared_model_generation: "gen:1".to_string(),
    };
    let decide = |entry: &str| -> Result<VerifiedContentDigest, String> {
        let mut requested = sample_requested(VerificationSourceSubjectKindV2::CommittedHead)?;
        let mut prepared = sample_prepared(VerificationSourceSubjectKindV2::CommittedHead)?;
        requested.unsupported_entries = vec![entry.to_string()];
        prepared.unsupported_entries = vec![entry.to_string()];
        let decision = decide_snapshot_binding(
            plan.clone(),
            requested,
            Some(prepared),
            VerificationLiveSubjectRelationV1::NotApplicable,
        )?;
        Ok(decision.binding.normalized_binding_identity)
    };
    let first = decide("symlink:src/a")?;
    let second = decide("symlink:src/b")?;
    assert_ne!(
        first, second,
        "distinct unsupported inventories must not share a binding identity"
    );
    Ok(())
}
