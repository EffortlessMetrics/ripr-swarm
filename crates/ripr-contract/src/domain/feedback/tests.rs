use super::*;

fn identity(snapshot: &str, item: Option<&str>) -> ResultIdentity {
    ResultIdentity {
        snapshot_id: snapshot.to_string(),
        canonical_item: item.map(str::to_string),
        route_digest: Some("add_missing_test".to_string()),
        attempt_id: None,
        receipt_id: None,
    }
}

#[test]
fn unknown_reason_lists_codes_without_naming_a_flag() -> Result<(), String> {
    // Stored receipts read by `feedback export` also go through `parse`,
    // and export takes no `--reason`; only `feedback record` adds the
    // flag to this message (#15257).
    let message = match FeedbackReason::parse("future_reason") {
        Ok(reason) => return Err(format!("unknown reason parsed as {reason:?}")),
        Err(message) => message,
    };
    assert!(!message.contains("--reason"), "{message}");
    for reason in FeedbackReason::all() {
        assert!(message.contains(reason.as_str()), "{message}");
    }
    Ok(())
}

#[test]
fn every_reason_maps_onto_one_of_the_five_judgments() {
    for reason in FeedbackReason::all() {
        let _ = reason.judgment();
        assert_eq!(FeedbackReason::parse(reason.as_str()).ok(), Some(reason));
    }
    assert_eq!(
        FeedbackReason::UsefulLimitation.judgment(),
        FeedbackJudgment::Useful
    );
    assert_eq!(
        FeedbackReason::WrongDiscriminator.judgment(),
        FeedbackJudgment::Incorrect
    );
    assert_eq!(
        FeedbackReason::UnclearExplanation.judgment(),
        FeedbackJudgment::Unclear
    );
    assert_eq!(
        FeedbackReason::TooSlow.judgment(),
        FeedbackJudgment::Expensive
    );
    assert_eq!(
        FeedbackReason::ManualReviewPreferred.judgment(),
        FeedbackJudgment::IntentionalNoAction
    );
    assert!(FeedbackReason::Other.requires_note());
    assert!(!FeedbackReason::UsefulLimitation.requires_note());
}

#[test]
fn actor_kind_is_not_review_status() {
    assert_ne!(
        ActorKind::Agent.as_str(),
        ReviewStatus::ReviewedAccepted.as_str()
    );
    assert!(!ReviewStatus::Unreviewed.is_reviewed());
    assert!(ReviewStatus::ReviewedAccepted.is_reviewed());
}

#[test]
fn snapshot_is_required_and_file_line_is_not_identity() -> Result<(), String> {
    let missing = ResultIdentity {
        snapshot_id: String::new(),
        canonical_item: None,
        route_digest: None,
        attempt_id: None,
        receipt_id: None,
    };
    let error = missing
        .validate()
        .err()
        .ok_or_else(|| "empty snapshot must fail".to_string())?;
    assert!(error.contains("--snapshot"));
    assert!(error.contains("file and line"));
    Ok(())
}

#[test]
fn useful_limitation_may_omit_canonical_item() -> Result<(), String> {
    identity("snap-1", None)
        .validate()
        .map_err(|error| format!("limitation without a gap id is a valid identity: {error}"))?;
    Ok(())
}

#[test]
fn other_requires_a_note_and_explicit_judgment() -> Result<(), String> {
    let mut payload = FeedbackPayload {
        identity: identity("snap-1", None),
        actor_kind: ActorKind::Human,
        review_status: ReviewStatus::Unreviewed,
        review_actor_kind: None,
        reason: FeedbackReason::Other,
        judgment_override: None,
        note: None,
    };
    let error = payload
        .validate()
        .err()
        .ok_or_else(|| "other without note".to_string())?;
    assert!(error.contains("other"));
    assert!(error.contains("--note"));
    payload.note = Some("custom operator judgment".to_string());
    let error = payload
        .validate()
        .err()
        .ok_or_else(|| "other without judgment".to_string())?;
    assert!(error.contains("--judgment"));
    payload.judgment_override = Some(FeedbackJudgment::Expensive);
    payload
        .validate()
        .map_err(|error| format!("other with note and judgment: {error}"))?;
    assert_eq!(payload.judgment(), FeedbackJudgment::Expensive);
    Ok(())
}

#[test]
fn closed_reason_rejects_a_mismatched_judgment() -> Result<(), String> {
    let payload = FeedbackPayload {
        identity: identity("snap-1", None),
        actor_kind: ActorKind::Human,
        review_status: ReviewStatus::Unreviewed,
        review_actor_kind: None,
        reason: FeedbackReason::UsefulLimitation,
        judgment_override: Some(FeedbackJudgment::Incorrect),
        note: None,
    };
    let error = payload
        .validate()
        .err()
        .ok_or_else(|| "mismatched judgment".to_string())?;
    assert!(error.contains("--judgment"));
    assert!(error.contains("other"));
    Ok(())
}

#[test]
fn absent_live_identity_is_current_not_staleness() {
    assert_eq!(
        classify_reference(&identity("snap-1", None), None),
        ReferenceState::Current
    );
}

#[test]
fn reviewed_feedback_requires_a_review_actor() -> Result<(), String> {
    let payload = FeedbackPayload {
        identity: identity("snap-1", Some("gap:example")),
        actor_kind: ActorKind::Agent,
        review_status: ReviewStatus::ReviewedAccepted,
        review_actor_kind: None,
        reason: FeedbackReason::UsefulActionable,
        judgment_override: None,
        note: None,
    };
    let error = payload
        .validate()
        .err()
        .ok_or_else(|| "reviewed without actor".to_string())?;
    assert!(error.contains("--review-actor"));
    Ok(())
}

#[test]
fn same_file_line_different_item_is_a_different_identity() {
    let left = identity("snap-1", Some("gap:alpha"));
    let right = identity("snap-1", Some("gap:beta"));
    assert_ne!(left, right);
    assert_eq!(
        classify_reference(&left, Some(&right)),
        ReferenceState::Mismatched
    );
}

#[test]
fn a_later_attempt_keeps_the_historical_reference() {
    let mut stored = identity("snap-1", Some("gap:alpha"));
    stored.attempt_id = Some("attempt-a".to_string());
    let mut live = stored.clone();
    live.attempt_id = Some("attempt-b".to_string());
    assert_eq!(
        classify_reference(&stored, Some(&live)),
        ReferenceState::Historical
    );
}

#[test]
fn payload_excludes_timestamp_from_identity() {
    let payload = FeedbackPayload {
        identity: identity("snap-1", Some("gap:alpha")),
        actor_kind: ActorKind::Human,
        review_status: ReviewStatus::Unreviewed,
        review_actor_kind: None,
        reason: FeedbackReason::UsefulLimitation,
        judgment_override: None,
        note: None,
    };
    let first = payload.canonical_bytes();
    let second = payload.canonical_bytes();
    assert_eq!(first, second);
    assert!(!first.contains("recorded_at"));
    assert!(!first.contains("unix_ms"));
}

fn closed_reason_payload() -> FeedbackPayload {
    FeedbackPayload {
        identity: identity("snap-1", Some("item-1")),
        actor_kind: ActorKind::Agent,
        review_status: ReviewStatus::Unreviewed,
        review_actor_kind: None,
        reason: FeedbackReason::TooSlow,
        judgment_override: None,
        note: None,
    }
}

#[test]
fn one_control_character_in_an_identity_is_refused_by_flag() -> Result<(), String> {
    let refusal = |edit: fn(&mut ResultIdentity)| {
        let mut subject = identity("snap-1", Some("item-1"));
        edit(&mut subject);
        subject
            .validate()
            .err()
            .ok_or_else(|| "a control character was accepted".to_string())
    };
    assert!(
        refusal(|subject| subject.snapshot_id = "snap\u{7}1".to_string())?
            .contains("--snapshot must not contain control")
    );
    assert!(
        refusal(|subject| subject.canonical_item = Some("item\n1".to_string()))?
            .contains("feedback --item must be")
    );
    assert!(
        refusal(|subject| subject.attempt_id = Some(" ".to_string()))?
            .contains("feedback --attempt must be")
    );
    assert!(
        refusal(|subject| subject.receipt_id = Some("r\t1".to_string()))?
            .contains("feedback --receipt must be")
    );
    assert_eq!(identity("snap-1", Some("item-1")).validate(), Ok(()));
    Ok(())
}

#[test]
fn normalized_drops_only_a_matching_override_on_a_closed_reason() {
    let mut matching = closed_reason_payload();
    matching.judgment_override = Some(FeedbackJudgment::Expensive);
    assert_eq!(matching.normalized().judgment_override, None);

    let mut mismatched = closed_reason_payload();
    mismatched.judgment_override = Some(FeedbackJudgment::Useful);
    assert_eq!(
        mismatched.normalized().judgment_override,
        Some(FeedbackJudgment::Useful)
    );

    let mut other = closed_reason_payload();
    other.reason = FeedbackReason::Other;
    other.judgment_override = Some(FeedbackReason::Other.judgment());
    assert_eq!(
        other.normalized().judgment_override,
        Some(FeedbackReason::Other.judgment())
    );
}

#[test]
fn note_limit_admits_exactly_the_maximum_and_one_nul_is_refused() -> Result<(), String> {
    let mut at_limit = closed_reason_payload();
    at_limit.note = Some("n".repeat(FEEDBACK_NOTE_MAX_BYTES));
    assert_eq!(at_limit.validate(), Ok(()));

    let mut over_limit = closed_reason_payload();
    over_limit.note = Some("n".repeat(FEEDBACK_NOTE_MAX_BYTES + 1));
    assert!(
        over_limit
            .validate()
            .err()
            .ok_or_else(|| "an oversized note was accepted".to_string())?
            .contains("--note exceeds")
    );

    let mut nul = closed_reason_payload();
    nul.note = Some("a\0b".to_string());
    assert!(
        nul.validate()
            .err()
            .ok_or_else(|| "a NUL in the note was accepted".to_string())?
            .contains("must not contain NUL")
    );
    Ok(())
}

fn payload(reason: FeedbackReason) -> FeedbackPayload {
    FeedbackPayload {
        identity: identity("snap-1", Some("gap:alpha")),
        actor_kind: ActorKind::Agent,
        review_status: ReviewStatus::Unreviewed,
        review_actor_kind: None,
        reason,
        judgment_override: None,
        note: None,
    }
}

fn other(judgment: FeedbackJudgment, note: &str) -> FeedbackPayload {
    FeedbackPayload {
        judgment_override: Some(judgment),
        note: Some(note.to_string()),
        ..payload(FeedbackReason::Other)
    }
}

#[test]
fn every_closed_token_parses_back_to_its_value() {
    for judgment in [
        FeedbackJudgment::Useful,
        FeedbackJudgment::Incorrect,
        FeedbackJudgment::Unclear,
        FeedbackJudgment::Expensive,
        FeedbackJudgment::IntentionalNoAction,
    ] {
        assert_eq!(FeedbackJudgment::parse(judgment.as_str()), Ok(judgment));
    }
    assert_eq!(
        FeedbackJudgment::IntentionalNoAction.as_str(),
        "intentional_no_action"
    );
    for actor in [ActorKind::Human, ActorKind::Agent, ActorKind::Unknown] {
        assert_eq!(ActorKind::parse(actor.as_str()), Ok(actor));
    }
    assert_eq!(
        [ActorKind::Human, ActorKind::Agent, ActorKind::Unknown].map(ActorKind::as_str),
        ["human", "agent", "unknown"]
    );
    for status in [
        ReviewStatus::Unreviewed,
        ReviewStatus::ReviewedAccepted,
        ReviewStatus::ReviewedRejected,
    ] {
        assert_eq!(ReviewStatus::parse(status.as_str()), Ok(status));
    }
    assert_eq!(ReviewStatus::ReviewedRejected.as_str(), "reviewed_rejected");
    assert_eq!(
        [
            ReferenceState::Current,
            ReferenceState::Historical,
            ReferenceState::Mismatched
        ]
        .map(ReferenceState::as_str),
        ["current", "historical", "mismatched"]
    );
    for reason in FeedbackReason::all() {
        assert_eq!(FeedbackReason::parse(reason.as_str()), Ok(reason));
    }
    assert_eq!(FeedbackJudgment::parse("Useful").ok(), None);
    assert_eq!(ActorKind::parse("bot").ok(), None);
    assert_eq!(ReviewStatus::parse("reviewed").ok(), None);
    assert_eq!(FeedbackReason::parse("").ok(), None);
}

#[test]
fn each_optional_identity_is_refused_when_blank_or_holding_a_control_character() {
    type Field = fn(&mut ResultIdentity) -> &mut Option<String>;
    let fields: [(&str, Field); 4] = [
        ("--item", |id| &mut id.canonical_item),
        ("--route-digest", |id| &mut id.route_digest),
        ("--attempt", |id| &mut id.attempt_id),
        ("--receipt", |id| &mut id.receipt_id),
    ];
    for (label, field) in fields {
        for bad in [" ", "", "id\n2", "id\u{7}"] {
            let mut subject = identity("snap-1", Some("gap:alpha"));
            *field(&mut subject) = Some(bad.to_string());
            assert_eq!(
                subject.validate(),
                Err(format!(
                    "feedback {label} must be a non-empty identity without control characters; pass the id exactly as the finding printed it"
                )),
                "{label} {bad:?}"
            );
        }
        let mut absent = identity("snap-1", Some("gap:alpha"));
        *field(&mut absent) = None;
        assert_eq!(absent.validate(), Ok(()), "{label}");
    }
    let mut control = identity("snap\t1", None);
    assert!(control.validate().err().is_some());
    control.snapshot_id = "snap-1".to_string();
    assert_eq!(control.validate(), Ok(()));
}

#[test]
fn the_note_limit_counts_bytes_and_admits_exactly_the_maximum() {
    let at_limit = other(
        FeedbackJudgment::Useful,
        &"a".repeat(FEEDBACK_NOTE_MAX_BYTES),
    );
    assert_eq!(at_limit.validate(), Ok(()));
    let over = other(
        FeedbackJudgment::Useful,
        &"a".repeat(FEEDBACK_NOTE_MAX_BYTES + 1),
    );
    assert_eq!(
        over.validate(),
        Err("feedback --note exceeds 1024 bytes; use a shorter note".to_string())
    );
    // 512 two-byte characters fit; one more does not.
    let multibyte = other(FeedbackJudgment::Useful, &"\u{e9}".repeat(513));
    assert!(multibyte.validate().err().is_some());
    assert_eq!(
        other(FeedbackJudgment::Useful, "a\0b").validate(),
        Err("feedback --note must not contain NUL; remove the NUL character and retry".to_string())
    );
    // A closed reason may still carry a note.
    let noted = FeedbackPayload {
        note: Some("context".to_string()),
        ..payload(FeedbackReason::TooSlow)
    };
    assert_eq!(noted.validate(), Ok(()));
}

#[test]
fn an_unreviewed_payload_cannot_carry_a_review_actor() {
    let carried = FeedbackPayload {
        review_actor_kind: Some(ActorKind::Human),
        ..payload(FeedbackReason::TooSlow)
    };
    assert_eq!(
        carried.validate(),
        Err("unreviewed feedback cannot carry --review-actor; drop it or set --review".to_string())
    );
    let reviewed = FeedbackPayload {
        review_status: ReviewStatus::ReviewedRejected,
        review_actor_kind: Some(ActorKind::Agent),
        ..payload(FeedbackReason::TooSlow)
    };
    assert_eq!(reviewed.validate(), Ok(()));
}

#[test]
fn canonical_bytes_list_every_identity_field_in_a_fixed_order() {
    let full = FeedbackPayload {
        identity: ResultIdentity {
            snapshot_id: "snap-1".to_string(),
            canonical_item: Some("gap:alpha".to_string()),
            route_digest: Some("route-1".to_string()),
            attempt_id: Some("attempt-2".to_string()),
            receipt_id: Some("receipt-3".to_string()),
        },
        actor_kind: ActorKind::Human,
        review_status: ReviewStatus::ReviewedAccepted,
        review_actor_kind: Some(ActorKind::Agent),
        reason: FeedbackReason::Other,
        judgment_override: Some(FeedbackJudgment::Expensive),
        note: Some("slow on CI".to_string()),
    };
    assert_eq!(
        full.canonical_bytes(),
        "v1\nsnapshot=snap-1\nitem=gap:alpha\nroute=route-1\nattempt=attempt-2\nreceipt=receipt-3\nactor=human\nreview=reviewed_accepted\nreview_actor=agent\nreason=other\njudgment=expensive\nnote=slow on CI\n"
    );
    let mut sparse = payload(FeedbackReason::TooSlow);
    sparse.identity.canonical_item = None;
    sparse.identity.route_digest = None;
    assert_eq!(
        sparse.canonical_bytes(),
        "v1\nsnapshot=snap-1\nitem=\nroute=\nattempt=\nreceipt=\nactor=agent\nreview=unreviewed\nreview_actor=\nreason=too_slow\njudgment=expensive\nnote=\n"
    );
}
