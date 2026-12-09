#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use super::{is_outside_root, merged_commit_files};

/// #16381: a held inline target joins the premise files once, after
/// them; a target the premise already names is not repeated.
#[test]
fn merged_commit_files_adds_the_inline_target_once() {
    let premise = vec!["src/extra.rs".to_string()];
    assert_eq!(
        merged_commit_files(&premise, Some("src/lib.rs")),
        ["src/extra.rs", "src/lib.rs"]
    );
    let premise = vec!["src/lib.rs".to_string(), "src/extra.rs".to_string()];
    assert_eq!(
        merged_commit_files(&premise, Some("src/lib.rs")),
        ["src/lib.rs", "src/extra.rs"]
    );
    assert_eq!(merged_commit_files(&premise, None), premise);
}

/// Only a `../` spelling (#13962) is outside the root; a name that merely
/// starts with dots is inside it.
#[test]
fn is_outside_root_reads_only_parent_spellings() {
    assert!(is_outside_root("../src/lib.rs"));
    assert!(is_outside_root(".."));
    assert!(!is_outside_root("..hidden/lib.rs"));
    assert!(!is_outside_root("src/lib.rs"));
}

/// #16409: each observation maps to one JSON premise state, and only a
/// premise with no known block or an unobserved one keeps
/// `next.repair_command`. An
/// unreadable premise is `premise_unknown`, never `clean`; a held inline
/// target that differs from HEAD blocks the start even when the premise
/// names no file.
#[test]
fn repair_start_gate_reads_each_observation_without_calling_unknown_clean() {
    use super::{
        PilotRepairStartState as State, RepairStartGate, RepairStartObservation, StartStep,
    };
    use crate::app::SeamStartPremise as Premise;
    let root = std::path::Path::new(".");
    let gate = |target: Option<&str>, premise: Option<Premise>, step: Option<StartStep>| {
        RepairStartGate::from_observation(
            root,
            &RepairStartObservation {
                target: target.map(|path| super::HeldInlineTarget {
                    path: path.to_string(),
                    commit_hazard: None,
                }),
                premise,
                step,
            },
        )
    };
    let dirty = |files: &[&str]| Premise::Dirty {
        files: files.iter().map(|file| file.to_string()).collect(),
        commit_hazards: Vec::new(),
    };
    let commit = "git -C . --literal-pathspecs commit -m \"<message>\" -- src/lib.rs";

    let unobserved = gate(None, None, None);
    assert_eq!(unobserved.state, State::NotObserved);
    assert!(!unobserved.withholds_start());
    // Not observed stays not observed even with a dirty inline target:
    // the premise itself was never asked.
    assert_eq!(
        gate(Some("src/lib.rs"), None, None).state,
        State::NotObserved
    );

    let clean = gate(None, Some(dirty(&[])), None);
    assert_eq!(clean.state, State::NoKnownBlock);
    assert!(!clean.withholds_start() && clean.files.is_empty() && clean.commit.is_none());

    let required = gate(
        None,
        Some(dirty(&["src/lib.rs"])),
        Some(StartStep::Commit(commit.to_string(), "production change")),
    );
    assert_eq!(required.state, State::CommitRequired);
    assert!(required.withholds_start());
    assert_eq!(required.files, ["src/lib.rs"]);
    assert_eq!(required.commit.as_deref(), Some(commit));

    let target_only = gate(Some("src/lib.rs"), Some(dirty(&[])), None);
    assert_eq!(target_only.state, State::CommitRequired);
    assert!(target_only.withholds_start());
    assert_eq!(target_only.files, ["src/lib.rs"]);
    let shared = super::commit_step_command(root, &target_only.files);
    assert!(shared.is_some());
    assert_eq!(target_only.commit, shared);

    let unknown = gate(
        None,
        Some(Premise::Unreadable("could not".to_string())),
        None,
    );
    assert_eq!(unknown.state, State::PremiseUnknown);
    assert!(unknown.withholds_start());
    assert_eq!(unknown.advisory.as_deref(), Some("could not"));

    let withheld = gate(None, Some(Premise::Withheld("top-level".to_string())), None);
    assert_eq!(withheld.state, State::StartWithheld);
    assert!(withheld.withholds_start());

    let line_break = gate(
        Some("src/a\nb.rs"),
        Some(dirty(&[])),
        Some(StartStep::Withheld("could not".to_string())),
    );
    assert_eq!(line_break.state, State::StartWithheld);
    assert!(line_break.withholds_start() && line_break.commit.is_none());

    // #16409: a file a path commit would not record as it is offers
    // neither a commit nor the start, only a read-only inspect command.
    use crate::edit_cage::PathCommitHazard as Hazard;
    let hazards = [
        ("src/lib.rs".to_string(), Hazard::StagedDiffers),
        ("src/other.rs".to_string(), Hazard::StagedDiffers),
    ];
    let staged = gate(
        Some("src/lib.rs"),
        Some(dirty(&["src/other.rs"])),
        Some(super::unsafe_commit_step(root, &hazards)),
    );
    assert_eq!(staged.state, State::PathCommitUnsafe);
    assert!(staged.withholds_start() && staged.commit.is_none());
    assert_eq!(staged.files, ["src/lib.rs", "src/other.rs"]);
    assert!(
        staged.inspect.as_deref().is_some_and(|inspect| inspect
            .ends_with(" --literal-pathspecs diff --cached -- src/lib.rs src/other.rs")),
        "{staged:?}"
    );
    // An untracked file alone is inspected with `status`, and its reason
    // says it is untracked, not that it has staged changes.
    let step = super::unsafe_commit_step(root, &[("src/new.rs".to_string(), Hazard::Untracked)]);
    let (advisory, inspect) = match &step {
        StartStep::UnsafeCommit {
            advisory, inspect, ..
        } => (advisory.as_str(), inspect.as_str()),
        _ => ("", ""),
    };
    assert!(
        inspect
            .ends_with(" --literal-pathspecs status --short --untracked-files=all -- src/new.rs")
    );
    assert!(advisory.contains("`src/new.rs` is untracked"), "{advisory}");
    assert!(!advisory.contains("staged changes"), "{advisory}");
    // A mix inspects every unsafe file in one read-only command: the
    // cached diff alone would leave the untracked file out.
    let mixed = super::unsafe_commit_step(
        root,
        &[
            ("src/lib.rs".to_string(), Hazard::StagedDiffers),
            ("src/new.rs".to_string(), Hazard::Untracked),
        ],
    );
    let inspect = match &mixed {
        StartStep::UnsafeCommit { inspect, .. } => inspect.as_str(),
        _ => "",
    };
    assert!(
        inspect.ends_with(
            " --literal-pathspecs status -v --untracked-files=all -- src/lib.rs src/new.rs"
        ),
        "{inspect}"
    );
}
