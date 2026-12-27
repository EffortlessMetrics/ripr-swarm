#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;
use crate::analysis::ClassifiedSeam;
use crate::analysis::seams::{
    ExpectedSink, RepoSeam, RequiredDiscriminator, SeamGripClass, SeamKind,
};
use crate::analysis::test_grip_evidence::{
    RelatedTestGrip, RelationConfidence, RelationReason, TestGripEvidence,
};
use crate::app::agent_brief::{
    AGENT_BRIEF_HARD_MAX_SEAMS, AgentBriefLine, AgentBriefPolicy, AgentBriefResolvedWorkingSet,
    DEFAULT_AGENT_BRIEF_MAX_SEAMS, select_agent_brief_seams,
};
use crate::config::{CONFIG_FILE_NAME, load_for_root};
use crate::domain::{
    Confidence, DiscriminatorShape, MissingDiscriminatorFact, OracleKind, OracleStrength,
    StageEvidence, StageState,
};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn stage(state: StageState) -> StageEvidence {
    StageEvidence::new(state, Confidence::Medium, "test stage")
}

fn classified() -> ClassifiedSeam {
    classified_at(880, 88)
}

fn classified_at(offset: usize, line: usize) -> ClassifiedSeam {
    let seam = RepoSeam::new(
        "src/pricing.rs",
        "pricing::discounted_total",
        SeamKind::PredicateBoundary,
        offset,
        line,
        "amount >= discount_threshold",
        RequiredDiscriminator::BoundaryValue {
            description: "amount >= discount_threshold".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    let seam_id = seam.id().clone();
    ClassifiedSeam {
        seam,
        class: SeamGripClass::WeaklyGripped,
        evidence: TestGripEvidence {
            seam_id,
            related_tests: vec![std::sync::Arc::new(RelatedTestGrip {
                assertion_targets_non_function: None,
                test_name: "below_threshold_has_no_discount".to_string(),
                file: PathBuf::from("tests/pricing.rs"),
                line: 12,
                test_target: Some(
                    crate::analysis::test_grip_evidence::TestTargetEvidence::fixture(
                        "below_threshold_has_no_discount",
                        std::path::Path::new("tests/pricing.rs"),
                        12,
                    ),
                ),
                oracle_kind: OracleKind::ExactValue,
                oracle_strength: OracleStrength::Strong,
                evidence_summary: "exact returned value assertion".to_string(),
                relation_reason: RelationReason::DirectOwnerCall,
                relation_confidence: RelationConfidence::High,
            })],
            reach: stage(StageState::Yes),
            unresolved_reach_limit: None,
            activate: stage(StageState::Yes),
            propagate: stage(StageState::Yes),
            observe: stage(StageState::Yes),
            discriminate: stage(StageState::Weak),
            observed_values: Vec::new(),
            missing_discriminators: vec![MissingDiscriminatorFact {
                value: "discount_threshold (equality boundary)".to_string(),
                reason: "observed values do not include the equality-boundary case".to_string(),
                flow_sink: None,
                shape: DiscriminatorShape::Other,
                drafted_boundary: None,
            }],
            new_test_target: None,
            statically_contradicted_related_tests: 0,
            repair_target_spelled_function_names: BTreeMap::new(),
        },
    }
}

fn temp_root(label: &str) -> Result<PathBuf, String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|err| format!("time moved backwards: {err}"))?
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ripr-agent-brief-render-{label}-{stamp}-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root)
        .map_err(|err| format!("create temp root {}: {err}", root.display()))?;
    Ok(root)
}

#[test]
fn sibling_recommendations_are_distinct_and_stable_on_the_same_line() {
    let working_set = AgentBriefResolvedWorkingSet::diff(
        "change.diff",
        vec![AgentBriefLine::new("src/pricing.rs", 88)],
    );
    let seams = [classified_at(880, 88), classified_at(890, 88)];
    let mut selection = select_agent_brief_seams(
        &seams,
        &working_set,
        3,
        AgentBriefPolicy::from_config(&RiprConfig::default()),
    );
    let names = |selection: &AgentBriefSelection<'_>| {
        brief_recommendations(&selection.top_seams)
            .into_iter()
            .map(|rec| rec.name)
            .collect::<Vec<_>>()
    };
    let original = names(&selection);
    assert_eq!(original.len(), 2);
    assert_ne!(original[0], original[1]);
    selection.top_seams.reverse();
    assert_eq!(
        names(&selection),
        [original[1].clone(), original[0].clone()]
    );
}

#[test]
fn line_range_profile_constructs_no_full_location_records() -> Result<(), String> {
    let seams = vec![classified()];
    let working_set = AgentBriefResolvedWorkingSet::diff(
        "change.diff",
        (1..=1000)
            .map(|line| AgentBriefLine::new("src/pricing.rs", line))
            .collect(),
    );
    let config = RiprConfig::default();
    let selection = select_agent_brief_seams(
        &seams,
        &working_set,
        1,
        AgentBriefPolicy::from_config(&config),
    );
    assert_eq!(selection.top_seams.len(), 1);
    CHANGED_LINE_RECORDS_CONSTRUCTED.with(|count| count.set(0));
    let ranged = render_agent_brief_line_ranges_json(
        Path::new("."),
        &Mode::Draft,
        &config,
        &working_set,
        &selection,
    )?;
    CHANGED_LINE_RECORDS_CONSTRUCTED.with(|count| {
        assert_eq!(
            count.get(),
            0,
            "range rendering must not construct discarded per-line JSON"
        )
    });
    let full = render_agent_brief_json(
        Path::new("."),
        &Mode::Draft,
        &config,
        &working_set,
        &selection,
    )?;
    CHANGED_LINE_RECORDS_CONSTRUCTED.with(|count| assert_eq!(count.get(), 1000));
    let full: Value = serde_json::from_str(&full).map_err(|error| error.to_string())?;
    let mut ranged: Value = serde_json::from_str(&ranged).map_err(|error| error.to_string())?;
    assert_eq!(ranged["rendering_profile"], "agent-brief-line-ranges-v1");
    ranged
        .as_object_mut()
        .ok_or("brief object")?
        .remove("rendering_profile");
    let locations = ranged["working_set"].as_object_mut().ok_or("working set")?;
    assert_eq!(
        locations.remove("changed_line_ranges"),
        Some(json!([{"file":"src/pricing.rs","ranges":[[1,1000]]}]))
    );
    assert!(!locations.contains_key("changed_lines"));
    locations.insert(
        "changed_lines".to_string(),
        full["working_set"]["changed_lines"].clone(),
    );
    assert_eq!(ranged, full);
    Ok(())
}

#[test]
fn working_set_encoding_preserves_empty_singleton_and_ordered_records() -> Result<(), String> {
    for lines in [
        Vec::new(),
        vec![AgentBriefLine::new("雪 /a,\".rs", 8)],
        vec![
            AgentBriefLine::new("雪 /a,\".rs", 3),
            AgentBriefLine::new("雪 /a,\".rs", 4),
            AgentBriefLine::new("雪 /a,\".rs", 4),
            AgentBriefLine::new("雪 /a,\".rs", 2),
            AgentBriefLine::new("b.rs", 9),
            AgentBriefLine::new("雪 /a,\".rs", 5),
        ],
    ] {
        let working_set = AgentBriefResolvedWorkingSet::diff("change.diff", lines);
        let full = working_set_json(&working_set, WorkingSetEncoding::Full);
        let mut ranged = working_set_json(&working_set, WorkingSetEncoding::LineRanges);
        let groups = ranged
            .as_object_mut()
            .ok_or("working set")?
            .remove("changed_line_ranges")
            .ok_or("ranges")?;
        let mut decoded = Vec::new();
        for group in groups.as_array().ok_or("groups")? {
            for pair in group["ranges"].as_array().ok_or("pairs")? {
                let start = pair[0].as_u64().ok_or("start")?;
                let end = pair[1].as_u64().ok_or("end")?;
                for line in start..=end {
                    decoded.push(json!({"file":group["file"],"line":line}));
                }
            }
        }
        ranged["changed_lines"] = Value::Array(decoded);
        assert_eq!(ranged, full);
    }
    Ok(())
}

#[test]
fn agent_brief_json_renders_ranked_seam_summary() -> Result<(), String> {
    let seams = vec![classified()];
    let working_set = AgentBriefResolvedWorkingSet::diff(
        "change.diff",
        vec![AgentBriefLine::new("src/pricing.rs", 88)],
    );
    let config = RiprConfig::default();
    let selection = select_agent_brief_seams(
        &seams,
        &working_set,
        3,
        AgentBriefPolicy::from_config(&config),
    );

    let json = render_agent_brief_json(
        Path::new("."),
        &Mode::Draft,
        &config,
        &working_set,
        &selection,
    )?;
    let value: Value = serde_json::from_str(&json).map_err(|err| err.to_string())?;

    assert_eq!(value["schema_version"], AGENT_BRIEF_SCHEMA_VERSION);
    assert!(value["limits"].get("omitted_by_policy").is_none());
    assert_eq!(value["scope"], "working_set");
    assert_eq!(value["working_set"]["source"], "diff");
    assert_eq!(value["limits"]["returned"], 1);
    assert_eq!(
        value["top_seams"][0]["why_now"]["reason"],
        "changed_line_intersects_seam"
    );
    assert_eq!(
        value["top_seams"][0]["packet_ref"]["format"],
        "agent-seam-packets-json"
    );
    assert_eq!(
        value["top_seams"][0]["nearest_strong_test_to_imitate"]["name"],
        "below_threshold_has_no_discount"
    );
    assert_eq!(
        value["top_seams"][0]["candidate_values"][0]["value"],
        "discount_threshold (equality boundary)"
    );
    assert!(
        value["next"]["after_snapshot_command"]
            .as_str()
            .is_some_and(|command| command.contains("--format repo-exposure-json"))
    );
    // A fresh checkout has no target/ripr/workflow, so the first write
    // must create the directory its redirect targets.
    let before = value["next"]["before_snapshot_command"]
        .as_str()
        .ok_or("before_snapshot_command is missing or not a string")?;
    let (prepare, check) = before
        .split_once(" && ")
        .ok_or_else(|| format!("before command prepares nothing: {before}"))?;
    let workflow_dir = prepare
        .strip_prefix("mkdir -p ")
        .ok_or_else(|| format!("unexpected prepare step: {prepare}"))?;
    let redirect = check
        .rsplit_once(" > ")
        .map(|(_, target)| target)
        .ok_or_else(|| format!("before command has no redirect: {check}"))?;
    assert_eq!(
        Path::new(redirect).parent(),
        Some(Path::new(workflow_dir)),
        "{before}"
    );
    Ok(())
}

#[cfg(unix)]
fn literal_backslash_brief() -> Result<Value, String> {
    let seams = vec![classified()];
    let working_set = AgentBriefResolvedWorkingSet::diff(
        "change.diff",
        vec![AgentBriefLine::new("src/pricing.rs", 88)],
    );
    let config = RiprConfig::default();
    let selection = select_agent_brief_seams(
        &seams,
        &working_set,
        3,
        AgentBriefPolicy::from_config(&config),
    );
    let rendered = render_agent_brief_json(
        Path::new("/tmp/team\\repo"),
        &Mode::Draft,
        &config,
        &working_set,
        &selection,
    )?;
    let value: Value = serde_json::from_str(&rendered).map_err(|err| err.to_string())?;
    assert_eq!(value["limits"]["returned"], 1);
    Ok(value)
}

#[cfg(unix)]
#[test]
fn agent_brief_next_commands_preserve_literal_backslash_unix_root() -> Result<(), String> {
    let value = literal_backslash_brief()?;
    assert_eq!(
        value["next"]["inspect_packet"],
        r"mkdir -p '/tmp/team\repo/target/ripr/workflow' && ripr check --root '/tmp/team\repo' --mode draft --format agent-seam-packets-json > '/tmp/team\repo/target/ripr/workflow/agent-seam-packets.json'"
    );
    assert_eq!(
        value["next"]["verify_after_edit"],
        r"ripr agent verify --root '/tmp/team\repo' --before target/ripr/workflow/before.repo-exposure.json --after target/ripr/workflow/after.repo-exposure.json --json"
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn agent_brief_next_snapshot_commands_preserve_literal_backslash_unix_root() -> Result<(), String> {
    let value = literal_backslash_brief()?;
    let verification = &value["next"];
    assert_eq!(
        verification["before_snapshot_command"],
        r"mkdir -p '/tmp/team\repo/target/ripr/workflow' && ripr check --root '/tmp/team\repo' --mode draft --format repo-exposure-json > '/tmp/team\repo/target/ripr/workflow/before.repo-exposure.json'"
    );
    assert_eq!(
        verification["after_snapshot_command"],
        r"mkdir -p '/tmp/team\repo/target/ripr/workflow' && ripr check --root '/tmp/team\repo' --mode draft --format repo-exposure-json > '/tmp/team\repo/target/ripr/workflow/after.repo-exposure.json'"
    );
    assert_eq!(
        verification["verify_after_edit"],
        r"ripr agent verify --root '/tmp/team\repo' --before target/ripr/workflow/before.repo-exposure.json --after target/ripr/workflow/after.repo-exposure.json --json"
    );
    Ok(())
}

#[test]
fn agent_brief_json_renders_loaded_config_and_empty_file_scope() -> Result<(), String> {
    let root = temp_root("loaded-config")?;
    std::fs::write(root.join(CONFIG_FILE_NAME), "[analysis]\nmode = \"fast\"\n")
        .map_err(|err| format!("write ripr.toml: {err}"))?;
    let config = load_for_root(&root)?;
    let working_set =
        AgentBriefResolvedWorkingSet::files(vec![PathBuf::from(".\\src\\pricing.rs")]);
    let selection = AgentBriefSelection {
        requested: 0,
        returned: 0,
        default: DEFAULT_AGENT_BRIEF_MAX_SEAMS,
        hard_cap: AGENT_BRIEF_HARD_MAX_SEAMS,
        top_seams: Vec::new(),
        warnings: vec!["configured-off seam omitted".to_string()],
        omitted_by_cap: 0,
        omitted_by_policy: 0,
        withheld_changed_gaps: Vec::new(),
        fully_judged_changed_functions: Vec::new(),
        omitted_static_limited: 0,
        omitted_strongly_gripped: 0,
        omitted_unresolved_owners: Default::default(),
        omitted_unresolved_new_owners: Default::default(),
    };

    let json = render_agent_brief_json(&root, &Mode::Fast, &config, &working_set, &selection)?;
    let value: Value = serde_json::from_str(&json).map_err(|err| err.to_string())?;
    std::fs::remove_dir_all(&root)
        .map_err(|err| format!("remove temp root {}: {err}", root.display()))?;

    assert_eq!(value["config"]["state"], "loaded");
    assert!(
        value["config"]["path"]
            .as_str()
            .is_some_and(|path| path.ends_with(CONFIG_FILE_NAME))
    );
    assert!(
        value["config"]["fingerprint"]
            .as_str()
            .is_some_and(|fingerprint| fingerprint.starts_with("fnv1a64:"))
    );
    assert_eq!(value["working_set"]["source"], "files");
    assert_eq!(value["working_set"]["files"][0], "./src/pricing.rs");
    assert_eq!(value["limits"]["requested"], 0);
    assert_eq!(value["warnings"][0], "configured-off seam omitted");
    // #17072: with no seam selected there is no packet to inspect and no
    // focused test to measure, so every `next` command is null. The #3872
    // root anchoring stays pinned on the seam-selecting briefs above.
    for field in [
        "inspect_packet",
        "before_snapshot_command",
        "after_snapshot_command",
        "verify_after_edit",
    ] {
        assert!(value["next"][field].is_null(), "next.{field}: {value}");
    }
    Ok(())
}

#[test]
fn empty_brief_discloses_scoped_selection_omissions() -> Result<(), String> {
    let mut limited = classified();
    limited.evidence.propagate = stage(StageState::Unknown);
    let explicit = AgentBriefResolvedWorkingSet::seam_id(limited.seam.id().as_str());
    let mut covered = classified();
    covered.class = SeamGripClass::StronglyGripped;
    let seams = [limited, covered];
    let files = AgentBriefResolvedWorkingSet::files(vec!["src/pricing.rs".into()]);
    let config = RiprConfig::default();
    let lines = vec![AgentBriefLine::new("src/pricing.rs", 88)];
    let diff = AgentBriefResolvedWorkingSet::diff("change.diff", lines.clone());
    let base = AgentBriefResolvedWorkingSet::base("main", lines);
    for (inventory, scope, expected) in [
        (&seams[..1], &files, Some((1, 1))),
        (&seams[1..], &diff, Some((1, 0))),
        (&seams[..0], &base, Some((0, 0))),
        (&seams[..1], &explicit, None),
    ] {
        let selection =
            select_agent_brief_seams(inventory, scope, 3, AgentBriefPolicy::from_config(&config));
        let raw =
            render_agent_brief_json(Path::new("."), &Mode::Draft, &config, scope, &selection)?;
        let brief: Value = serde_json::from_str(&raw).map_err(|err| err.to_string())?;
        assert_eq!(brief["top_seams"], json!([]));
        let limits = &brief["limits"];
        for (field, count) in [
            ("cap_omitted_seams", expected.map(|_| 0)),
            ("omitted_by_policy", expected.map(|(policy, _)| policy)),
            (
                "static_limited_omitted_seams",
                expected.map(|(_, limited)| limited),
            ),
        ] {
            assert_eq!(
                limits.get(field).cloned(),
                count.map(Value::from),
                "{field}"
            );
        }
    }
    Ok(())
}

#[test]
fn agent_brief_config_fingerprint_changes_with_source_text() {
    let left = config_text_identity("[analysis]\nmode = \"fast\"\n");
    let right = config_text_identity("[analysis]\nmode = \"deep\"\n");

    assert!(left.starts_with("fnv1a64:"));
    assert_eq!(left.len(), "fnv1a64:0000000000000000".len());
    assert_ne!(left, right);
}

#[test]
fn verification_omits_suggested_test_command_for_not_applicable_target() -> Result<(), String> {
    // #7391: `cargo test not_applicable` matches zero tests and exits 0,
    // so a not-applicable repair target must serialize a null suggested
    // command instead of a literal filter that silently selects nothing.
    let value = verification_json("not_applicable");
    if !value["suggested_test_command"].is_null() {
        return Err(format!(
            "not_applicable target leaked a suggested command: {}",
            value["suggested_test_command"]
        ));
    }
    let concrete = verification_json("parse_port_exact_error_variant");
    let command = concrete["suggested_test_command"]
        .as_str()
        .ok_or("concrete target must keep a suggested command")?;
    if command != "cargo test parse_port_exact_error_variant" {
        return Err(format!("unexpected suggested command: {command}"));
    }
    Ok(())
}

/// #13673: per-seam verification carries no command a top-level `next`
/// field already states, so a many-seam brief does not repeat them.
#[test]
fn seam_verification_carries_only_the_suggested_test_command() {
    let value = verification_json("parse_port_exact_error_variant");
    let keys: Vec<&String> = value
        .as_object()
        .map(|o| o.keys().collect())
        .unwrap_or_default();
    assert_eq!(keys, vec!["suggested_test_command"], "{value}");
}

/// #14683: a selected seam's arm result renders as `arm_result` beside
/// the unchanged head `expression`, and a seam without one has no key.
#[test]
fn agent_brief_renders_arm_result_only_when_read() -> Result<(), String> {
    let seams = vec![classified()];
    let working_set = AgentBriefResolvedWorkingSet::diff(
        "change.diff",
        vec![AgentBriefLine::new("src/pricing.rs", 88)],
    );
    let config = RiprConfig::default();
    let mut selection = select_agent_brief_seams(
        &seams,
        &working_set,
        3,
        AgentBriefPolicy::from_config(&config),
    );
    let render = |selection: &crate::app::agent_brief::AgentBriefSelection<'_>| {
        render_agent_brief_json(
            Path::new("repo"),
            &Mode::Draft,
            &config,
            &working_set,
            selection,
        )
        .and_then(|rendered| {
            serde_json::from_str::<Value>(&rendered).map_err(|err| err.to_string())
        })
    };
    let plain = render(&selection)?;
    assert!(plain["top_seams"][0].get("arm_result").is_none(), "{plain}");
    let expression = plain["top_seams"][0]["expression"].clone();

    selection.top_seams[0].arm_result = Some("450".to_string());
    let named = render(&selection)?;
    assert_eq!(named["top_seams"][0]["arm_result"], "450", "{named}");
    assert_eq!(named["top_seams"][0]["expression"], expression, "{named}");
    Ok(())
}

/// #12078 trial: an agent shown `arm_result: "450"` pinned the
/// pre-change value. A brief that names a seam says once that its values
/// are the changed code's behavior to pin while a changed line reaches
/// every seam; a brief a changed line does not reach calls them the
/// current source's behavior; an empty brief adds nothing.
#[test]
fn agent_brief_names_seam_values_as_changed_behavior_to_pin() -> Result<(), String> {
    let named_seams = vec![classified()];
    let no_seams: Vec<ClassifiedSeam> = Vec::new();
    let config = RiprConfig::default();
    let working_set = AgentBriefResolvedWorkingSet::diff(
        "change.diff",
        vec![AgentBriefLine::new("src/pricing.rs", 88)],
    );
    // A change that reaches no seam in this file: the repository fallback
    // names the same seam without a changed line behind it (#15361 review).
    let elsewhere = AgentBriefResolvedWorkingSet::diff(
        "comment-only.diff",
        vec![AgentBriefLine::new("docs/README.md", 3)],
    );
    let render = |seams: &[ClassifiedSeam], set: &AgentBriefResolvedWorkingSet| {
        let selection =
            select_agent_brief_seams(seams, set, 3, AgentBriefPolicy::from_config(&config));
        render_agent_brief_json(Path::new("repo"), &Mode::Draft, &config, set, &selection).and_then(
            |rendered| serde_json::from_str::<Value>(&rendered).map_err(|err| err.to_string()),
        )
    };
    let named = render(&named_seams, &working_set)?;
    assert_eq!(
        named["top_seams"].as_array().map(Vec::len),
        Some(1),
        "{named}"
    );
    assert_eq!(
        named["top_seams"][0]["why_now"]["reason"], "changed_line_intersects_seam",
        "{named}"
    );
    assert_eq!(named["value_basis"], VALUE_BASIS_NOTE, "{named}");
    // #20247: the note asks for the value the change is meant to produce,
    // and for a report when the code does otherwise, so a wrong change is
    // not pinned by the test written for it.
    assert!(VALUE_BASIS_NOTE.contains("assert what the change is meant to do"));
    assert!(VALUE_BASIS_NOTE.contains("if the code does otherwise, report it"));
    assert!(!VALUE_BASIS_NOTE.contains("does now"));
    // A change from `>` to `>=` leaves an input below the boundary with
    // the value it had before, and a test must assert that value.
    assert!(VALUE_BASIS_NOTE.contains("an input the change left alone keeps its value"));
    // Candidate values mix missing-discriminator records (an expected
    // value on an error seam) with inputs observed in existing tests, and
    // the producer does not record which is which, so the note must not
    // call them all inputs nor all expected values.
    assert!(
        VALUE_BASIS_NOTE.contains("`candidate_values`: inputs or values to assert"),
        "{VALUE_BASIS_NOTE}"
    );
    assert!(VALUE_BASIS_NOTE.contains("not all of one kind"));
    assert!(!VALUE_BASIS_NOTE.contains("are inputs"));
    assert!(!VALUE_BASIS_NOTE.contains("are expected values"));

    let fallback = render(&named_seams, &elsewhere)?;
    assert_eq!(
        fallback["top_seams"].as_array().map(Vec::len),
        Some(1),
        "{fallback}"
    );
    assert_eq!(
        fallback["top_seams"][0]["why_now"]["reason"], "repo_actionable_fallback",
        "{fallback}"
    );
    assert_eq!(
        fallback["value_basis"], VALUE_BASIS_SOURCE_NOTE,
        "{fallback}"
    );
    // The fallback's value is the source's existing one: the note may not
    // call it changed code, and says where the changed-code reading lives.
    assert!(!VALUE_BASIS_SOURCE_NOTE.contains("changed code: assert"));
    assert!(VALUE_BASIS_SOURCE_NOTE.contains("current source behavior"));
    assert!(VALUE_BASIS_SOURCE_NOTE.contains("`why_now.reason` is `changed_line_intersects_seam`"));
    // #20247 review: a brief that mixes a changed-line seam with others, or
    // names a changed seam by its ID, prints this note, so it asks for the
    // intended value too.
    assert!(VALUE_BASIS_SOURCE_NOTE.contains("assert what it is meant to do"));
    assert!(VALUE_BASIS_SOURCE_NOTE.contains("if it does otherwise, report it"));
    assert!(!VALUE_BASIS_SOURCE_NOTE.contains("does now"));
    assert!(
        VALUE_BASIS_SOURCE_NOTE.contains("`candidate_values`: inputs or values to assert"),
        "{VALUE_BASIS_SOURCE_NOTE}"
    );
    assert!(VALUE_BASIS_SOURCE_NOTE.contains("not all of one kind"));
    assert!(!VALUE_BASIS_SOURCE_NOTE.contains("are inputs"));
    assert!(!VALUE_BASIS_SOURCE_NOTE.contains("are expected values"));
    assert_ne!(VALUE_BASIS_NOTE, VALUE_BASIS_SOURCE_NOTE);

    let empty = render(&no_seams, &working_set)?;
    assert_eq!(
        empty["top_seams"].as_array().map(Vec::len),
        Some(0),
        "{empty}"
    );
    assert!(empty.get("value_basis").is_none(), "{empty}");
    Ok(())
}
