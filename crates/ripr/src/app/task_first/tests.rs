#![cfg(not(ripr_lib_test_skip = "app"))]
/// A changed finding bound by location to one strongly gripped seam at
/// line 88 (#15926 gripped-seam reading).
fn gripped_reading_fixture() -> crate::analysis::ClassifiedSeam {
    let mut entry = crate::app::repair_card_handoff::tests::spanned_twin_boundary_entry(
        10,
        88,
        crate::analysis::seams::SeamSpan {
            start_line: 88,
            end_line: 88,
            start_column: 1,
            end_column: 10,
        },
    );
    entry.class = crate::analysis::seams::SeamGripClass::StronglyGripped;
    entry
}

fn located_finding(id: &str, reached: bool) -> crate::domain::Finding {
    let mut finding = crate::app::repair_card_handoff::tests::producer_gap_finding(
        id,
        "gap:rust:src/pricing.rs:pricing::discounted_total:predicate_boundary:predicate",
        "src/pricing.rs",
        "pricing::discounted_total",
        "predicate",
    );
    finding.probe.location.line = 88;
    if !reached {
        finding.class = crate::domain::ExposureClass::NoStaticPath;
        finding.ripr.reach.state = crate::domain::StageState::No;
        finding.ripr.reach.summary = format!(
            "No static test path found for the changed owner {}",
            crate::domain::UNREFERENCED_IN_WORKSPACE
        );
        finding.related_tests.clear();
    }
    finding
}

fn open_reading(
    findings: &[crate::domain::Finding],
) -> Result<(crate::domain::ExposureClass, String), String> {
    let entry = gripped_reading_fixture();
    match super::check_reading_from_findings(findings, &entry, std::slice::from_ref(&entry)) {
        super::CheckReadingOfGrippedSeam::Open { class, reason } => Ok((class, reason)),
        _ => Err("the bound finding must open the gripped seam".to_string()),
    }
}

/// #15926: an unreferenced no-path finding is start-eligible, but the
/// gripped-seam reading still says no test reaches it, and does not say
/// check offers no start.
#[test]
fn a_gripped_seam_read_as_unreferenced_says_no_test_reaches_it() -> Result<(), String> {
    let finding = located_finding("finding:unref", false);
    if !finding.is_unreferenced_no_static_path() {
        return Err("fixture: the finding must read as unreferenced".to_string());
    }
    let (class, reason) = open_reading(std::slice::from_ref(&finding))?;
    if class != crate::domain::ExposureClass::NoStaticPath {
        return Err(format!(
            "the reading must keep the no-path class: {class:?}"
        ));
    }
    if !reason.contains("finds no test that reaches this changed code")
        || reason.contains("tests reach it")
        || reason.contains("could not confirm")
        || reason.contains("offers no repair start")
    {
        return Err(format!(
            "wrong reason for an unreferenced finding: {reason}"
        ));
    }
    Ok(())
}

/// #15926: with a reached gap and an unreferenced no-path finding on the
/// same seam, the reached gap leads in either report order.
#[test]
fn a_reached_gap_leads_an_unreferenced_reading_in_either_order() -> Result<(), String> {
    let reached = located_finding("finding:reached", true);
    let unreferenced = located_finding("finding:unref", false);
    for findings in [
        vec![reached.clone(), unreferenced.clone()],
        vec![unreferenced.clone(), reached.clone()],
    ] {
        let (class, reason) = open_reading(&findings)?;
        if class != reached.class || !reason.contains("tests reach it but do not clearly notice it")
        {
            return Err(format!("the reached gap must lead: {class:?}: {reason}"));
        }
    }
    Ok(())
}

/// #18028: the open reason claims a reaching test only for a weak or
/// reachable class whose reach stage is established; the class label prefix
/// (the machine-facing `error.message` lead) is unchanged either way.
#[test]
fn open_reason_claims_reach_only_where_reach_is_established() -> Result<(), String> {
    use crate::domain::{ExposureClass, StageState};
    const REACHED: &str = "(tests reach it but do not clearly notice it)";
    const UNCONFIRMED: &str = "(ripr could not confirm that a test reaches it, so it cannot tell whether tests notice it)";
    for (class, label) in [
        (ExposureClass::WeaklyExposed, "weak"),
        (ExposureClass::ReachableUnrevealed, "unrevealed"),
    ] {
        let mut finding = located_finding("finding:reach", true);
        finding.class = class.clone();
        finding.ripr.reach.state = StageState::Yes;
        let (_, reason) = open_reading(std::slice::from_ref(&finding))?;
        if !reason.starts_with(&format!(
            "`ripr check` reads this changed code as {label} ("
        )) || !reason.contains(REACHED)
            || reason.contains("could not confirm")
        {
            return Err(format!("{class:?} with confirmed reach: {reason}"));
        }
        // Negative control: the same class with an unconfirmed reach stage.
        for state in [StageState::Weak, StageState::Unknown, StageState::Opaque] {
            let mut unconfirmed = finding.clone();
            unconfirmed.ripr.reach.state = state.clone();
            let (_, reason) = open_reading(std::slice::from_ref(&unconfirmed))?;
            if !reason.starts_with(&format!(
                "`ripr check` reads this changed code as {label} ("
            )) || !reason.contains(UNCONFIRMED)
                || reason.contains("tests reach it")
            {
                return Err(format!("{class:?} with reach {state:?}: {reason}"));
            }
        }
        // A callee-only "yes" disclaims owner invocation, so it is unconfirmed too.
        let mut callee_only = finding.clone();
        callee_only.ripr.reach.summary = format!(
            "{} a helper the owner calls",
            crate::domain::CALLEE_ONLY_REACH_PREFIX
        );
        let (_, reason) = open_reading(std::slice::from_ref(&callee_only))?;
        if !reason.contains(UNCONFIRMED) || reason.contains("tests reach it") {
            return Err(format!("{class:?} callee-only reach: {reason}"));
        }
    }
    Ok(())
}

#[test]
fn build_output_refusal_is_decided_by_variant_not_wording() {
    use crate::edit_cage::BuildOutputPreconditionError::{Inspection, NotIgnored};
    // Wording that matches none of the production text still takes the
    // typed hold, because the variant decides.
    let (code, message) = build_output_precondition_refusal(
        "`ripr repair seam-1`",
        NotIgnored("completely reworded detail".to_string()),
    );
    assert_eq!(code, Some(RepairRefusalCode::BuildOutputNotIgnored));
    assert!(message.contains("completely reworded detail Nothing was started."));
    assert!(message.contains("\nnext: add Cargo's build directory to .gitignore"));
    // The reverse: production wording carried by an inspection failure
    // never becomes the typed hold.
    let (code, _) = build_output_precondition_refusal(
        "`ripr repair seam-1`",
        Inspection(
            "requires Cargo's build directory to be Git-ignored before the test edit".to_string(),
        ),
    );
    assert_eq!(code, None);
}

/// #14931: the before phase's start refusal reaches the façade as
/// rendered text; its typed code is recovered only from an exact line.
#[test]
fn split_stderr_line_inverts_message_with_stderr_line_for_every_code() {
    for code in RepairRefusalCode::ALL {
        let message = code.message_with_stderr_line("Plain words.\nnext: do it\n");
        assert_eq!(
            RepairRefusalCode::split_stderr_line(&message),
            Some((code, "Plain words.\nnext: do it")),
            "{message}"
        );
    }
    for message in [
        "no code line",
        "prose\nripr: refusal code=not_a_code disposition=terminal",
        // A known code with the wrong disposition is not its line.
        "prose\nripr: refusal code=awaiting_edit disposition=terminal",
        "ripr: refusal code=awaiting_edit disposition=retryable",
    ] {
        assert_eq!(
            RepairRefusalCode::split_stderr_line(message),
            None,
            "{message}"
        );
    }
}

/// #14931: the `cli_refusal` schema's closed `code` and `disposition`
/// enums carry every repair/continue code and disposition, so the JSON
/// document a typed refusal writes under `--json` validates.
#[test]
fn cli_refusal_schema_names_every_refusal_code_and_disposition() -> Result<(), String> {
    let text = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/ripr/cli-refusal.schema.json"),
    )
    .map_err(|error| format!("read cli-refusal schema: {error}"))?;
    let schema: serde_json::Value =
        serde_json::from_str(&text).map_err(|error| format!("parse schema: {error}"))?;
    let error = &schema["properties"]["error"]["properties"];
    let enum_of = |key: &str| -> Vec<String> {
        error[key]["enum"]
            .as_array()
            .map(|values| {
                values
                    .iter()
                    .filter_map(|value| value.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    };
    let codes = enum_of("code");
    let dispositions = enum_of("disposition");
    for code in RepairRefusalCode::ALL {
        if !codes.iter().any(|known| known == code.as_str()) {
            return Err(format!("schema code enum misses {}", code.as_str()));
        }
        let disposition = code.disposition().as_str();
        if !dispositions.iter().any(|known| known == disposition) {
            return Err(format!("schema disposition enum misses {disposition}"));
        }
    }
    if dispositions.len() != 4 {
        return Err(format!("unexpected dispositions {dispositions:?}"));
    }
    Ok(())
}

/// #11597: the refusal-code vocabulary is closed and snake_case, every
/// code is unique, each is documented with its disposition in
/// `docs/EXIT_CODES.md`, and the stderr line carries both.
#[test]
fn refusal_codes_are_unique_documented_and_render_one_line() -> Result<(), String> {
    let docs = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/EXIT_CODES.md"),
    )
    .map_err(|error| format!("read EXIT_CODES.md: {error}"))?;
    let mut seen = std::collections::BTreeSet::new();
    for code in RepairRefusalCode::ALL {
        let name = code.as_str();
        if !seen.insert(name) {
            return Err(format!("duplicate refusal code {name}"));
        }
        if !name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte == b'_')
        {
            return Err(format!("refusal code {name} is not snake_case"));
        }
        let row = format!(
            "| `{name}` | {} | `{}` |",
            if matches!(
                code,
                RepairRefusalCode::NoTestRoute
                    | RepairRefusalCode::EditCageViolation
                    | RepairRefusalCode::AttemptStale
                    | RepairRefusalCode::AttemptIncomparable
            ) {
                "2"
            } else {
                "3"
            },
            code.disposition().as_str()
        );
        if !docs.contains(&row) {
            return Err(format!("EXIT_CODES.md is missing the row `{row}`"));
        }
        let line = code.stderr_line();
        if line.contains('\n')
            || line
                != format!(
                    "ripr: refusal code={name} disposition={}",
                    code.disposition().as_str()
                )
        {
            return Err(format!("unexpected stderr line {line:?}"));
        }
    }
    // Retryable and terminal states are told apart by disposition alone.
    if RepairRefusalCode::AwaitingEdit.disposition() != RepairRefusalDisposition::Retryable
        || RepairRefusalCode::EditCageViolation.disposition() != RepairRefusalDisposition::Terminal
    {
        return Err("awaiting_edit must be retryable and a cage violation terminal".to_string());
    }
    for (state, expected) in [
        (
            RepairAttemptState::Failed,
            RepairRefusalCode::EditCageViolation,
        ),
        (RepairAttemptState::Stale, RepairRefusalCode::AttemptStale),
        (
            RepairAttemptState::Incomparable,
            RepairRefusalCode::AttemptIncomparable,
        ),
    ] {
        if RepairRefusalCode::for_finished_state(&state) != expected {
            return Err(format!("finished state {state:?} must map to {expected:?}"));
        }
    }
    Ok(())
}

use super::*;
use crate::analysis::REPAIR_SEAM_CEILING;
use std::collections::BTreeMap;

/// #13340: a repair start over a walk whose evidence warm failed refuses
/// with the pass-wide `producer_failure` error instead of reading the
/// opaque stand-ins as "no eligible seam". Every gate maps it to its
/// existing refusal; the unarmed control stays loaded.
#[test]
fn repair_gates_fail_closed_on_a_failed_evidence_warm() -> Result<(), String> {
    use crate::analysis::test_grip_evidence::WarmPanicGuard;
    let make_root = |label: &str| -> Result<std::path::PathBuf, String> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("ripr-warm-{label}-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"warm\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )
        .map_err(|error| error.to_string())?;
        std::fs::write(
            root.join("src/lib.rs"),
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }\n",
        )
        .map_err(|error| error.to_string())?;
        Ok(root)
    };

    // Unarmed control on its own root, so its cached healthy walk cannot
    // answer the armed runs: the repair inventory and the gate load.
    let control_root = make_root("control")?;
    let _control_guard = TempRootGuard {
        root: control_root.clone(),
    };
    let control_config = load_for_root(&control_root)?;
    let (classified, _) = inventory_for_repair(&control_root, &control_config)?;
    assert!(!classified.is_empty(), "fixture must classify seams");
    assert!(matches!(
        load_gate_state(&control_root, false),
        GateState::Loaded { .. }
    ));

    let root = make_root("armed")?;
    let _guard = TempRootGuard { root: root.clone() };
    let config = load_for_root(&root)?;

    for point in [1u8, 2u8] {
        let _armed = WarmPanicGuard::arm(point);
        let Err(error) = inventory_for_repair(&root, &config) else {
            return Err(format!("point {point}: inventory_for_repair must refuse"));
        };
        assert!(error.contains("producer_failure"), "{error}");
        assert!(error.contains("pass-wide"), "{error}");

        let Err(subject) = resolve_repair_subject_outcome(&root, "gap:rust:src/lib.rs:1") else {
            return Err(format!("point {point}: the subject resolver must refuse"));
        };
        assert!(subject.contains("producer_failure"), "{subject}");

        let Err(start) = resolve_repair_start(&root, None) else {
            return Err(format!("point {point}: the start resolver must refuse"));
        };
        assert!(start.contains("producer_failure"), "{start}");

        match load_gate_state(&root, false) {
            GateState::Unavailable(why) => assert!(why.contains("producer_failure"), "{why}"),
            _ => return Err(format!("point {point}: the gate must be unavailable")),
        }

        let selection = crate::app::selector::select_finding_with_seam_reverse(
            &[],
            &root,
            &config,
            "0123456789abcdef",
        );
        assert!(
            matches!(
                selection,
                crate::app::selector::FindingSelection::Undecided(
                    crate::app::selector::SelectorLimitation::InventoryUnreadable
                )
            ),
            "point {point}: the selector must be undecided, not a clean miss"
        );
    }
    Ok(())
}

/// #13945: the status gate's inventory must not rewrite, prune or add any
/// seam-cache file, because a repair attempt's bound verdict can list those
/// files. The same inventory with the default gate does write them, so the
/// unchanged snapshot is attributable to the read-only gate.
#[test]
fn read_only_gate_inventory_leaves_the_seam_cache_untouched() -> Result<(), String> {
    fn snapshot(
        dir: &Path,
        out: &mut std::collections::BTreeMap<std::path::PathBuf, Vec<u8>>,
    ) -> Result<(), String> {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Ok(());
        };
        for entry in entries {
            let path = entry.map_err(|error| error.to_string())?.path();
            if path.is_dir() {
                snapshot(&path, out)?;
            } else {
                let bytes = std::fs::read(&path).map_err(|error| error.to_string())?;
                out.insert(path, bytes);
            }
        }
        Ok(())
    }
    let cache_files = |root: &Path| -> Result<_, String> {
        let mut files = std::collections::BTreeMap::new();
        snapshot(
            &crate::analysis::seam_cache::cache_base_dir(root),
            &mut files,
        )?;
        Ok(files)
    };
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("ripr-readonly-gate-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    let _guard = TempRootGuard { root: root.clone() };
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"gate\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .map_err(|error| error.to_string())?;
    let lib = root.join("src/lib.rs");
    std::fs::write(
        &lib,
        "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }\n",
    )
    .map_err(|error| error.to_string())?;

    // Cold cache: the read-only gate still loads the inventory and writes
    // nothing.
    assert!(matches!(
        load_gate_state(&root, true),
        GateState::Loaded { .. }
    ));
    assert!(
        cache_files(&root)?.is_empty(),
        "a read-only gate must not create cache files"
    );

    // Discriminating control: the default gate populates the cache.
    assert!(matches!(
        load_gate_state(&root, false),
        GateState::Loaded { .. }
    ));
    let warm = cache_files(&root)?;
    assert!(!warm.is_empty(), "the default gate must populate the cache");

    // New source bytes miss every cache key. The read-only gate leaves the
    // warm snapshot byte-identical; the default gate then changes it.
    std::fs::write(
        &lib,
        "pub fn discount(amount: i32, threshold: i32) -> bool { amount > threshold }\n",
    )
    .map_err(|error| error.to_string())?;
    assert!(matches!(
        load_gate_state(&root, true),
        GateState::Loaded { .. }
    ));
    assert_eq!(
        cache_files(&root)?,
        warm,
        "read-only gate mutated the cache"
    );
    assert!(matches!(
        load_gate_state(&root, false),
        GateState::Loaded { .. }
    ));
    assert_ne!(
        cache_files(&root)?,
        warm,
        "the default gate must record the changed source"
    );
    Ok(())
}

/// #23758: an explicit `gap:rust:` item is resolved against its own file, so
/// a repository past the repair ceiling does not refuse it. The premise comes
/// from the producer: a scope of every file is cut past the ceiling. Controls:
/// an item whose own file is past the ceiling still refuses, naming the
/// change, and a stale id in a small file reads as unknown, not as truncated.
#[test]
fn named_gap_item_resolves_in_a_repository_past_the_seam_ceiling() -> Result<(), String> {
    let _stable_cap = crate::analysis::hold_seam_limit_mutators();
    if std::env::var_os(crate::analysis::REPO_EXPOSURE_SEAM_LIMIT_ENV).is_some() {
        return Err("unset the seam limit override to observe the default rule".to_string());
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_nanos();
    let root = std::env::temp_dir().join(format!("ripr-item-scope-{}-{stamp}", std::process::id()));
    let _guard = TempRootGuard { root: root.clone() };
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"itemscope\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(root.join("src/lib.rs"), "pub mod price;\npub mod bulk;\n")
        .map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("src/price.rs"),
        "pub fn over(x: i32) -> bool {\n    x > 5\n}\n",
    )
    .map_err(|error| error.to_string())?;
    let bulk: String = (0..REPAIR_SEAM_CEILING / 2 + 200)
        .map(|item| format!("pub fn bulk_{item}(v: i32) -> bool {{ v > {item} }}\n"))
        .collect();
    std::fs::write(root.join("src/bulk.rs"), bulk).map_err(|error| error.to_string())?;
    let config = load_for_root(&root)?;

    let every_file = crate::analysis::inventory_repair_scoped_seams_report(
        &root,
        &config,
        crate::analysis::RepositorySeamTotal::Counted,
        &|_| true,
    )?;
    let cut = every_file
        .limit_info
        .ok_or("the fixture must hold more seams than the repair ceiling")?;
    assert!(cut.total > REPAIR_SEAM_CEILING, "{cut:?}");

    let price = crate::analysis::inventory_repair_scoped_seams_report(
        &root,
        &config,
        crate::analysis::RepositorySeamTotal::NotNeeded,
        &|file| normalized_relative_path(file).ends_with("price.rs"),
    )?;
    let (entry, gap_id) = price
        .classified
        .iter()
        .find_map(|entry| {
            crate::analysis::canonical_gap::check_gap_id_for_seam(
                &crate::analysis::stable_path_text(entry.seam.file()),
                entry.seam.owner(),
                entry.seam.kind().as_str(),
                entry.seam.expression(),
            )
            .map(|id| (entry, id))
        })
        .ok_or("the small file must hold a seam with a check gap id")?;
    assert!(gap_id.starts_with("gap:rust:src/price.rs:"), "{gap_id}");

    let resolved = match resolve_repair_subject_outcome(&root, &gap_id)? {
        RepairSubjectOutcome::Seam(seam_id) | RepairSubjectOutcome::Ineligible { seam_id, .. } => {
            seam_id
        }
        _ => return Err(format!("{gap_id} must name its seam")),
    };
    assert_eq!(resolved, entry.seam.id().as_str());
    // The menu of a bare start prints exact seam ids, so those resolve too.
    let by_seam_id = match resolve_repair_subject_outcome(&root, entry.seam.id().as_str())? {
        RepairSubjectOutcome::Seam(seam_id) | RepairSubjectOutcome::Ineligible { seam_id, .. } => {
            seam_id
        }
        _ => return Err("an exact seam id must name its seam".to_string()),
    };
    assert_eq!(by_seam_id, entry.seam.id().as_str());

    let past = resolve_repair_subject_outcome(
        &root,
        "gap:rust:src/bulk.rs:bulk_0:predicate_boundary:predicate:v==0",
    );
    let Err(refusal) = past else {
        return Err("an item in a file past the ceiling must refuse".to_string());
    };
    assert!(
        refusal.contains("the seam inventory is truncated in the item's own file")
            && refusal.contains("wider gap budget")
            && !refusal.contains("narrow the change"),
        "{refusal}"
    );

    let stale = resolve_repair_subject_outcome(
        &root,
        "gap:rust:src/price.rs:nope:predicate_boundary:predicate:x==1",
    )?;
    assert!(
        matches!(stale, RepairSubjectOutcome::Unknown),
        "a stale id in a small file is unknown, not truncated"
    );
    Ok(())
}

/// #17045: a diff-scoped repair start runs evidence only for the seams its
/// keep predicate selects, reads them exactly as the whole-repository pass
/// does, and still counts every seam. Keeping everything is the negative
/// control: the counter then moves by the whole inventory.
#[test]
fn scoped_repair_inventory_runs_evidence_only_for_kept_seams() -> Result<(), String> {
    let _stable_cap = crate::analysis::hold_seam_limit_mutators();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_nanos();
    let root = std::env::temp_dir().join(format!("ripr-scoped-{}-{stamp}", std::process::id()));
    let _guard = TempRootGuard { root: root.clone() };
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"scoped\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .map_err(|error| error.to_string())?;
    let mut lib = String::new();
    for file in 0..4 {
        lib.push_str(&format!("pub mod m{file};\n"));
        let body: String = (0..5)
            .map(|item| format!("pub fn f{file}_{item}(x: i32) -> bool {{ x > {item} }}\n"))
            .collect();
        std::fs::write(root.join(format!("src/m{file}.rs")), body)
            .map_err(|error| error.to_string())?;
    }
    std::fs::write(root.join("src/lib.rs"), lib).map_err(|error| error.to_string())?;
    let config = load_for_root(&root)?;
    let (whole, _) = inventory_for_repair(&root, &config)?;
    assert!(whole.len() >= 8, "fixture must hold seams in several files");

    let in_m1 = |file: &Path| normalized_relative_path(file).ends_with("m1.rs");
    let counted = crate::analysis::RepositorySeamTotal::Counted;
    let before = crate::analysis::EVIDENCE_SEAMS_EVALUATED.get();
    let scoped =
        crate::analysis::inventory_repair_scoped_seams_report(&root, &config, counted, &in_m1)?;
    let ran = crate::analysis::EVIDENCE_SEAMS_EVALUATED.get() - before;
    assert!(!scoped.classified.is_empty());
    assert_eq!(
        ran,
        scoped.classified.len(),
        "evidence ran for kept seams only"
    );
    assert!(scoped.classified.len() < whole.len());
    assert_eq!(
        scoped.total_seams,
        whole.len(),
        "every seam is still counted"
    );
    for entry in &scoped.classified {
        let twin = whole
            .iter()
            .find(|other| other.seam.id() == entry.seam.id())
            .ok_or("a kept seam must exist in the whole inventory")?;
        assert_eq!(
            serde_json::to_string(entry).map_err(|e| e.to_string())?,
            serde_json::to_string(twin).map_err(|e| e.to_string())?,
            "a kept seam reads as it does in the whole pass"
        );
    }

    // Negative control: keeping every seam moves the counter by all of them.
    let before = crate::analysis::EVIDENCE_SEAMS_EVALUATED.get();
    let all =
        crate::analysis::inventory_repair_scoped_seams_report(&root, &config, counted, &|_| true)?;
    assert_eq!(
        crate::analysis::EVIDENCE_SEAMS_EVALUATED.get() - before,
        whole.len()
    );
    assert_eq!(all.classified.len(), whole.len());
    Ok(())
}

/// #17045 end to end through `resolve_repair_start` over a real Git
/// repository: a change in `src/price.rs` leaves `src/other.rs` unexamined,
/// the start is the one the whole-repository inventory names, the refusal for
/// a change touching no seam says the spots were not examined, and a diff with
/// no Rust production change still classifies the whole repository.
#[test]
fn scoped_repair_start_examines_only_the_changed_files_end_to_end() -> Result<(), String> {
    use crate::testing::fixture_git::fixture_git_ok as git_ok;
    let _stable_cap = crate::analysis::hold_seam_limit_mutators();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_nanos();
    let root = std::env::temp_dir().join(format!("ripr-scoped-git-{}-{stamp}", std::process::id()));
    let _guard = TempRootGuard { root: root.clone() };
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(root.join("tests")).map_err(|error| error.to_string())?;
    let write = |path: &str, text: &str| {
        std::fs::write(root.join(path), text).map_err(|error| error.to_string())
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"mini\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    write(".gitignore", "/target/\n")?;
    write("src/lib.rs", "pub mod price;\npub mod other;\n")?;
    write(
        "src/price.rs",
        "pub fn discount(amount: i32, threshold: i32) -> bool {\n    amount > threshold\n}\n",
    )?;
    let other: String = (0..6)
        .map(|item| format!("pub fn g{item}(x: i32) -> bool {{ x > {item} }}\n"))
        .collect();
    write("src/other.rs", &other)?;
    write(
        "tests/t.rs",
        "use mini::{other::*, price::*};\n#[test]\nfn far() { assert!(discount(100, 1)); }\n#[test]\nfn g() { assert!(g1(40)); }\n",
    )?;
    git_ok(&root, &["-c", "init.templateDir=", "init", "-q"])?;
    git_ok(&root, &["config", "user.email", "ripr@example.invalid"])?;
    git_ok(&root, &["config", "user.name", "RIPR Test"])?;
    git_ok(&root, &["config", "commit.gpgSign", "false"])?;
    git_ok(&root, &["add", "."])?;
    git_ok(&root, &["commit", "-qm", "base"])?;
    let config = load_for_root(&root)?;
    let whole = crate::analysis::inventory_classified_seams_at_with_config(&root, &config)?.0;
    let in_price = |entry: &crate::analysis::ClassifiedSeam| {
        normalized_relative_path(entry.seam.file()).ends_with("price.rs")
    };
    assert!(whole.iter().any(in_price) && whole.iter().any(|entry| !in_price(entry)));

    // A boundary change in price.rs: scoped evidence, the same start.
    write(
        "src/price.rs",
        "pub fn discount(amount: i32, threshold: i32) -> bool {\n    amount >= threshold\n}\n",
    )?;
    git_ok(&root, &["commit", "-qam", "boundary"])?;
    let before = crate::analysis::EVIDENCE_SEAMS_EVALUATED.get();
    let started = resolve_repair_start(&root, Some("HEAD~1"))?;
    let ran = crate::analysis::EVIDENCE_SEAMS_EVALUATED.get() - before;
    assert!(
        ran > 0 && ran < whole.len(),
        "scoped evidence ran {ran} of {}",
        whole.len()
    );
    let RepairStartDecision::Start { seam_id } = started.decision else {
        return Err("the changed boundary must start a repair".into());
    };
    let named = whole
        .iter()
        .filter(|entry| in_price(entry) && entry.seam.display_line() == 2)
        .map(|entry| entry.seam.id().as_str().to_string())
        .collect::<Vec<_>>();
    assert!(
        named.contains(&seam_id),
        "start {seam_id} not among {named:?}"
    );

    // A comment-only change touches no seam: the refusal names the spots in
    // the untouched file as not examined, and the total stays whole.
    write(
        "src/price.rs",
        "// note\npub fn discount(amount: i32, threshold: i32) -> bool {\n    amount >= threshold\n}\n",
    )?;
    git_ok(&root, &["commit", "-qam", "comment"])?;
    let refused = resolve_repair_start(&root, Some("HEAD~1"))?;
    let RepairStartDecision::NoEligible {
        total_seams,
        reasons,
        ..
    } = refused.decision
    else {
        return Err("a change touching no seam must refuse".into());
    };
    assert_eq!(total_seams, whole.len());
    assert!(
        reasons
            .iter()
            .any(|reason| reason.contains("were not examined")),
        "{reasons:?}"
    );

    // Fallback: a test-only diff has no Rust production line, so the whole
    // repository is classified.
    write(
        "tests/t.rs",
        "use mini::{other::*, price::*};\n#[test]\nfn far() { assert!(discount(100, 1)); }\n#[test]\nfn g() { assert!(g2(40)); }\n",
    )?;
    git_ok(&root, &["commit", "-qam", "tests"])?;
    let before = crate::analysis::EVIDENCE_SEAMS_EVALUATED.get();
    resolve_repair_start(&root, Some("HEAD~1"))?;
    let ran = crate::analysis::EVIDENCE_SEAMS_EVALUATED.get() - before;
    assert!(
        ran >= whole.len(),
        "the fallback classifies the whole repository: {ran}"
    );
    Ok(())
}

/// End to end over a real repository above the 10,000-seam default cap
/// (#1887): the plain inventory is cut, while the repair inventory, the
/// gate behind `ripr agent status` and the MCP completeness read all
/// agree the inventory is complete. The ordinary cap
/// is restored afterwards, and a repository past the ceiling still cuts.
#[test]
fn repair_surfaces_agree_on_a_repository_above_the_default_seam_cap() -> Result<(), String> {
    use crate::analysis::{DEFAULT_REPO_EXPOSURE_SEAM_LIMIT, SeamLimitSource};
    if std::env::var_os("RIPR_REPO_EXPOSURE_SEAM_LIMIT").is_some() {
        return Ok(());
    }
    let _stable_cap = crate::analysis::hold_seam_limit_mutators();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_nanos();
    let root = std::env::temp_dir().join(format!("ripr-widen-{}-{stamp}", std::process::id()));
    let _guard = TempRootGuard { root: root.clone() };
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"wide\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .map_err(|error| error.to_string())?;
    let write_module = |file: usize| -> Result<(), String> {
        let mut body = String::new();
        for item in 0..100 {
            body.push_str(&format!(
                "pub fn f{file}_{item}(x: i32) -> bool {{ x > {item} }}\n"
            ));
        }
        std::fs::write(root.join(format!("src/m{file}.rs")), body)
            .map_err(|error| error.to_string())
    };
    let write_lib = |modules: usize| -> Result<(), String> {
        let lib: String = (0..modules)
            .map(|file| format!("pub mod m{file};\n"))
            .collect();
        std::fs::write(root.join("src/lib.rs"), lib).map_err(|error| error.to_string())
    };
    // Calibrate the seams one 100-function module yields, so the fixture
    // lands between the default cap and the repair ceiling whatever the
    // extractor's per-function count is.
    write_module(0)?;
    write_lib(1)?;
    let config = load_for_root(&root)?;
    let per_module = crate::analysis::inventory_classified_seams_at_with_config(&root, &config)?
        .0
        .len();
    assert!(per_module > 0, "calibration module yields seams");
    let before_hit = crate::analysis::WORKSPACE_SEAMS_CLASSIFIED.get();
    assert_eq!(inventory_for_repair(&root, &config)?.0.len(), per_module);
    assert_eq!(
        crate::analysis::WORKSPACE_SEAMS_CLASSIFIED.get(),
        before_hit,
        "repair reuses a healthy complete ordinary entry"
    );

    let modules = (DEFAULT_REPO_EXPOSURE_SEAM_LIMIT + per_module) / per_module + 5;
    for file in 1..modules {
        write_module(file)?;
    }
    write_lib(modules)?;

    // A damaged ordinary entry must neither hide a widened entry nor
    // disable the cache-base trust checks on either lookup.
    let key = crate::analysis::workspace_cache_key_at_with_config(&root, &config)?;
    let [(entry_dir, _), _] =
        crate::analysis::seam_cache::RepoSeamFactCache::at(&root).entry_dirs();
    std::fs::create_dir_all(&entry_dir).map_err(|error| error.to_string())?;
    let damaged = entry_dir.join(key.filename());
    std::fs::write(&damaged, b"invalid cache entry").map_err(|error| error.to_string())?;

    // Run repair cold: an ordinary cached prefix would hide a redundant pass.
    let before = crate::analysis::WORKSPACE_SEAMS_CLASSIFIED.get();
    let (classified, info) = inventory_for_repair(&root, &config)?;
    assert_eq!(
        crate::analysis::WORKSPACE_SEAMS_CLASSIFIED.get() - before,
        classified.len()
    );
    assert!(info.is_none_or(|info| !info.is_truncated()));

    let before_hit = crate::analysis::WORKSPACE_SEAMS_CLASSIFIED.get();
    let (warm, limit) = inventory_for_repair(&root, &config)?;
    assert_eq!(warm.len(), classified.len());
    assert!(limit.is_none());
    assert_eq!(
        crate::analysis::WORKSPACE_SEAMS_CLASSIFIED.get(),
        before_hit,
        "a malformed ordinary entry must not hide a healthy widened entry"
    );
    std::fs::remove_file(damaged).map_err(|error| error.to_string())?;

    // The same input past a lower repair ceiling still returns the
    // original cap and its canonical prefix.
    let before_cut = crate::analysis::WORKSPACE_SEAMS_CLASSIFIED.get();
    let past_ceiling = crate::analysis::inventory_repair_seams_report(
        &root,
        &config,
        DEFAULT_REPO_EXPOSURE_SEAM_LIMIT + 1,
    )?;
    assert_eq!(
        crate::analysis::WORKSPACE_SEAMS_CLASSIFIED.get() - before_cut,
        DEFAULT_REPO_EXPOSURE_SEAM_LIMIT,
        "cold over-ceiling repair classifies exactly the ordinary prefix"
    );

    // The lower ceiling has written the ordinary prefix. Read it back
    // without reclassifying, so repair faces two healthy cache entries.
    let before_plain_hit = crate::analysis::WORKSPACE_SEAMS_CLASSIFIED.get();
    let (_, plain) = crate::analysis::inventory_classified_seams_at_with_config(&root, &config)?;
    assert_eq!(
        crate::analysis::WORKSPACE_SEAMS_CLASSIFIED.get(),
        before_plain_hit,
        "plain inventory reuses the healthy capped ordinary entry"
    );
    let plain = plain.ok_or("expected a limit fact")?;
    assert!(plain.is_truncated(), "fixture must exceed the default cap");
    assert_eq!(plain.analyzed, DEFAULT_REPO_EXPOSURE_SEAM_LIMIT);
    assert_eq!(plain.source, SeamLimitSource::Default);
    assert!(plain.total <= REPAIR_SEAM_CEILING, "fixture stays in range");

    assert_eq!(classified.len(), plain.total);

    let before_widened_hit = crate::analysis::WORKSPACE_SEAMS_CLASSIFIED.get();
    let (widened, widened_limit) = inventory_for_repair(&root, &config)?;
    assert_eq!(
        crate::analysis::WORKSPACE_SEAMS_CLASSIFIED.get(),
        before_widened_hit,
        "a healthy capped ordinary entry must not force widened repair to reclassify"
    );
    assert!(widened_limit.is_none());
    assert!(
        widened
            .iter()
            .map(|entry| entry.seam.id())
            .eq(classified.iter().map(|entry| entry.seam.id())),
        "repair must return the full widened entry rather than the ordinary prefix"
    );

    // #17045, #23758: the scoped repair start counts the whole repository
    // but classifies only the kept file, and judges the limit on that file.
    let in_m1 = |file: &Path| normalized_relative_path(file).ends_with("/m1.rs");
    let counted = crate::analysis::RepositorySeamTotal::Counted;
    let scoped =
        crate::analysis::inventory_repair_scoped_seams_report(&root, &config, counted, &in_m1)?;
    assert!(
        scoped.limit_info.is_none(),
        "a kept file within the limit is complete"
    );
    assert_eq!(scoped.total_seams, classified.len());
    assert!(!scoped.classified.is_empty() && scoped.classified.len() < classified.len());

    // Agent-status gate: same answer, not withheld as truncated.
    let gate = load_gate_state(&root, false);
    assert!(
        matches!(
            gate,
            GateState::Loaded {
                truncated: false,
                ..
            }
        ),
        "the status gate must use the widened inventory"
    );

    let cut = past_ceiling.limit_info.ok_or("expected the original cut")?;
    assert_eq!(
        (cut.analyzed, cut.total, cut.source),
        (plain.analyzed, plain.total, plain.source.clone())
    );
    // #23758: the scope-only total is the kept file's own seam count.
    let uncounted = crate::analysis::inventory_repair_scoped_seams_report(
        &root,
        &config,
        crate::analysis::RepositorySeamTotal::NotNeeded,
        &in_m1,
    )?;
    assert!(uncounted.limit_info.is_none());
    assert_eq!(uncounted.total_seams, scoped.classified.len());
    assert!(
        uncounted
            .classified
            .iter()
            .map(|entry| entry.seam.id())
            .eq(scoped.classified.iter().map(|entry| entry.seam.id()))
    );
    assert!(
        past_ceiling
            .classified
            .iter()
            .map(|entry| entry.seam.id())
            .eq(classified[..plain.analyzed]
                .iter()
                .map(|entry| entry.seam.id()))
    );

    // A declined Rust file leaves the known prefix truncated even when
    // every discovered seam fits. Changing the bytes forces a cache miss.
    std::fs::write(root.join("src/declined.rs"), [0xff]).map_err(|e| e.to_string())?;
    let (declined, info) = inventory_for_repair(&root, &config)?;
    let cut = info.ok_or("declined file must preserve the original cut")?;
    assert_eq!(
        (cut.analyzed, cut.total, cut.source),
        (plain.analyzed, plain.total, plain.source.clone())
    );
    assert_eq!(declined.len(), plain.analyzed);
    // #23758: with a declined Rust file the default limit is not widened.
    // The kept file is still within it, so that scope stays complete; a scope
    // of every file is past it, so that one is cut and classifies nothing.
    let scoped_declined =
        crate::analysis::inventory_repair_scoped_seams_report(&root, &config, counted, &in_m1)?;
    assert!(scoped_declined.limit_info.is_none());
    assert!(!scoped_declined.classified.is_empty());
    let every_file =
        crate::analysis::inventory_repair_scoped_seams_report(&root, &config, counted, &|_| true)?;
    let every_file_info = every_file
        .limit_info
        .ok_or("a scope past the unwidened limit must be cut")?;
    assert_eq!(
        (
            every_file_info.analyzed,
            every_file_info.total,
            every_file_info.source
        ),
        (plain.analyzed, plain.total, plain.source.clone())
    );
    assert!(every_file.classified.is_empty());

    // Later plain reads still return their ordinary cap.
    let (_, after) = crate::analysis::inventory_classified_seams_at_with_config(&root, &config)?;
    assert!(after.is_some_and(|info| info.is_truncated()));
    assert_eq!(
        crate::analysis::repo_exposure_seam_limit()?,
        Some((DEFAULT_REPO_EXPOSURE_SEAM_LIMIT, SeamLimitSource::Default))
    );
    Ok(())
}

fn key<'a>(
    kind: crate::analysis::seams::SeamKind,
    file: &'a str,
    line: usize,
    expression: &'a str,
) -> SeamKey<'a> {
    SeamKey {
        kind,
        file: Path::new(file),
        line,
        expression,
    }
}

/// A wrapper is matched only by the exact same-file, same-line error
/// variant; every near miss stays an open reason.
#[test]
fn wrapper_match_is_exact_and_never_looser() {
    use crate::analysis::seams::SeamKind::{ErrorVariant, ReturnValue};
    let variant = key(ErrorVariant, "src/lib.rs", 9, "Err(ParseError::Empty)");
    let wrapper = key(
        ReturnValue,
        "src/lib.rs",
        9,
        "return  Err(ParseError::Empty)",
    );
    assert!(
        restates_error_variant(&wrapper, &variant),
        "whitespace-insensitive match"
    );
    let near_misses = [
        (
            "different variant",
            key(
                ReturnValue,
                "src/lib.rs",
                9,
                "return Err(ParseError::TooLong)",
            ),
        ),
        (
            "different line",
            key(
                ReturnValue,
                "src/lib.rs",
                10,
                "return Err(ParseError::Empty)",
            ),
        ),
        (
            "different file",
            key(
                ReturnValue,
                "src/other.rs",
                9,
                "return Err(ParseError::Empty)",
            ),
        ),
        (
            "not a return value",
            key(
                ErrorVariant,
                "src/lib.rs",
                9,
                "return Err(ParseError::Empty)",
            ),
        ),
        (
            "bare expression",
            key(ReturnValue, "src/lib.rs", 9, "Err(ParseError::Empty)"),
        ),
        (
            "extra tail",
            key(
                ReturnValue,
                "src/lib.rs",
                9,
                "return Err(ParseError::Empty).into()",
            ),
        ),
    ];
    for (why, near) in &near_misses {
        assert!(
            !restates_error_variant(near, &variant),
            "{why} must not match"
        );
    }
    let not_variant = key(ReturnValue, "src/lib.rs", 9, "Err(ParseError::Empty)");
    assert!(
        !restates_error_variant(&wrapper, &not_variant),
        "the gripped sibling must be an error variant"
    );
}

/// #10978: the candidate list is bounded by the stop's own cap, and every
/// described candidate carries the bound root.
#[test]
fn decide_describes_only_the_candidates_the_stop_lists() -> Result<(), String> {
    let eligible: Vec<String> = (0..10).map(|n| format!("seam:{n}")).collect();
    let notes: Vec<RepairCandidateNote> = (0..10)
        .map(|n| note(&format!("src/lib.rs:{n}"), "x", &format!("seam:{n}")))
        .collect();
    let facts = RepairStartFacts {
        candidate_notes: &notes,
        ..facts(&eligible, 10, &[], 0, None)
    };
    match decide_repair_start(&facts)? {
        RepairStartDecision::Action(_, described) => {
            // The stop lists at most eight candidates.
            assert_eq!(described.len(), 8);
            assert_eq!(
                described.first().map(|n| n.location.as_str()),
                Some("src/lib.rs:0")
            );
            // The disclosure names the remainder and the route listing it.
            let text = render_repair_choice(&described, 10, ".");
            assert!(text.contains("10 different repairs"), "{text}");
            assert!(text.contains("2 more not shown"), "{text}");
            Ok(())
        }
        _ => Err("ten eligible seams must select".to_string()),
    }
}

fn note(location: &str, code: &str, seam: &str) -> RepairCandidateNote {
    RepairCandidateNote {
        location: location.to_string(),
        code: code.to_string(),
        test_need: crate::analysis::seams::SeamKind::ReturnValue.plain_test_need(),
        command: format!("ripr repair {seam} --root ."),
        column: None,
    }
}

/// #11111: two candidates on the same changed code are told apart by what
/// a test must check, the change is named once, and no line reads the same
/// as another; the closing line points at the command `ripr check` printed.
#[test]
fn same_change_candidates_are_told_apart_by_what_a_test_checks() {
    use crate::analysis::seams::SeamKind;
    let mut boundary = note("src/lib.rs:2", "age >= 18", "aaa");
    boundary.test_need = SeamKind::PredicateBoundary.plain_test_need();
    let value = note("src/lib.rs:2", "age >= 18", "bbb");
    let text = render_repair_choice(&[boundary, value], 2, ".");
    assert!(
        text.starts_with(
            "ripr can start a repair for the change at src/lib.rs:2 `age >= 18` in 2 ways"
        ),
        "{text}"
    );
    assert_eq!(text.matches("age >= 18").count(), 1, "{text}");
    assert!(
        text.contains(SeamKind::PredicateBoundary.plain_test_need()),
        "{text}"
    );
    assert!(
        text.contains(SeamKind::ReturnValue.plain_test_need()),
        "{text}"
    );
    let lines: Vec<&str> = text.lines().collect();
    let mut unique = lines.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), lines.len(), "no two lines may match:\n{text}");
    assert!(text.contains("If `ripr check` printed a `ripr repair` command"));
    for jargon in ["choose_item", "select_item", "seam", "PowerShell"] {
        assert!(!text.contains(jargon), "no `{jargon}`:\n{text}");
    }
}

/// Different changes keep their own location beside each choice.
#[test]
fn different_change_candidates_name_each_location() {
    let text = render_repair_choice(
        &[
            note("src/lib.rs:2", "a >= b", "aaa"),
            note("src/lib.rs:10", "c >= d", "bbb"),
        ],
        2,
        ".",
    );
    assert!(
        text.starts_with("ripr can start 2 different repairs"),
        "{text}"
    );
    assert!(text.contains("1. src/lib.rs:2  `a >= b`:"), "{text}");
    assert!(text.contains("2. src/lib.rs:10  `c >= d`:"), "{text}");
    assert!(!text.contains("more not shown"), "{text}");
}

/// A root with an apostrophe quotes differently in PowerShell, so each
/// concrete command is paired with its PowerShell spelling; an ordinary
/// root prints none.
#[test]
fn candidate_commands_carry_a_powershell_form_when_quoting_differs() {
    let root = "/home/o'neil/proj";
    // The Bash single-quote form is the stimulus on every host: Windows
    // prints a double-quoted root that PowerShell reads identically.
    let bash_root = crate::agent::loop_commands::shell_arg_for(root, false);
    let mut first = note("src/lib.rs:2", "a >= b", "aaa");
    first.command = format!("ripr repair aaa --root {bash_root}");
    let mut second = note("src/lib.rs:10", "c >= d", "bbb");
    second.command = format!("ripr repair bbb --root {bash_root}");
    let text = render_repair_choice(&[first, second], 2, root);
    for seam in ["aaa", "bbb"] {
        assert!(
            text.contains(&format!(
                "     (PowerShell) ripr repair {seam} --root '/home/o''neil/proj'\n"
            )),
            "{text}"
        );
    }
    assert!(
        !render_repair_choice(&[note("src/lib.rs:2", "a >= b", "aaa")], 1, ".")
            .contains("PowerShell")
    );
}

/// Two choices with the same location, code and test need are told apart
/// by column; distinct choices carry no column.
#[test]
fn identical_choices_are_told_apart_by_column() {
    let mut left = note("src/lib.rs:2", "a + a", "aaa");
    left.column = Some(5);
    let mut right = note("src/lib.rs:2", "a + a", "bbb");
    right.column = Some(11);
    let text = render_repair_choice(&[left, right], 2, ".");
    assert!(text.contains(" (column 5)\n"), "{text}");
    assert!(text.contains(" (column 11)\n"), "{text}");
    let mut other = note("src/lib.rs:9", "b", "ccc");
    other.column = Some(3);
    let plain = render_repair_choice(&[note("src/lib.rs:2", "a", "aaa"), other], 2, ".");
    assert!(!plain.contains("column"), "{plain}");
}

/// Descriptions follow the stop's ids and order, not the inventory's.
#[test]
fn notes_follow_the_stops_ids_and_order() {
    let eligible: Vec<String> = ["a", "b", "c"].map(String::from).to_vec();
    let notes: Vec<RepairCandidateNote> = ["a", "b", "c"].map(|id| note(id, "x", id)).to_vec();
    let stop: Vec<String> = ["c", "a", "zzz"].map(String::from).to_vec();
    assert_eq!(
        notes_for_stop_ids(&stop, &eligible, &notes),
        vec![note("c", "x", "c"), note("a", "x", "a")]
    );
}

/// #10978: only a genuinely missing edit target takes the plain refusal;
/// a malformed packet keeps its own diagnostic.
#[test]
fn missing_edit_target_is_told_from_other_cage_rejections() {
    let rejection = |packet: &str| {
        crate::app::repair_attempt::edit_cage_policy_from_packet(packet, "s")
            .err()
            .unwrap_or_default()
    };
    for packet in [
        r#"{"seam_id":"s","recommended_test":{"file":"not_applicable"}}"#,
        r#"{"seam_id":"s","allowed_edit_surface":[]}"#,
        r#"{"seam_id":"s","recommended_test":{}}"#,
    ] {
        let error = rejection(packet);
        assert!(is_missing_edit_target_error(&error), "{packet}: {error}");
    }
    for packet in [
        "not json",
        r#"{"seam_id":"other","allowed_edit_surface":["tests/t.rs"]}"#,
        r#"{"seam_id":"s","allowed_edit_surface":["tests/t.rs",7],"denied_edit_surface":[]}"#,
    ] {
        let error = rejection(packet);
        assert!(
            !error.is_empty() && !is_missing_edit_target_error(&error),
            "{packet}: {error}"
        );
    }
}
fn proposed_readiness(
    kind: crate::analysis::new_test_target::NewTestKind,
    file: &str,
) -> crate::analysis::repair_route::RepairRouteReadiness {
    use crate::analysis::new_test_target::{NewTestProposalProvenance, NewTestTargetProposal};
    use crate::analysis::repair_route::{
        RepairRouteReadiness, RepairRouteState, RepairTargetSelection,
    };
    RepairRouteReadiness {
        state: RepairRouteState::Ready,
        seam_id: String::new(),
        canonical_gap_id: None,
        required_evidence: Vec::new(),
        present_evidence: Vec::new(),
        missing_evidence: Vec::new(),
        target_selection: RepairTargetSelection::Proposed(NewTestTargetProposal {
            kind,
            file: std::path::PathBuf::from(file),
            owner: "price".to_string(),
            provenance: NewTestProposalProvenance::ProducerOwned,
            workspace_identity: String::new(),
        }),
        test_target: None,
        proposed_oracle: None,
        current_oracle: None,
        authority_boundary: "",
    }
}

/// A producer-proposed inline-unit target (no existing test target) names
/// its production file as the edit target, so a dirty one is held while a
/// clean one, an integration proposal and a missing target are not.
#[test]
fn held_inline_target_follows_the_selected_proposal_file() -> Result<(), String> {
    use crate::analysis::new_test_target::NewTestKind;
    use crate::analysis::repair_route::RepairTargetSelection;
    use crate::testing::fixture_git::fixture_git_ok as git_ok;
    let root = std::env::temp_dir().join(format!(
        "ripr-held-inline-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|err| err.to_string())?
            .as_nanos()
    ));
    std::fs::create_dir_all(root.join("src")).map_err(|err| err.to_string())?;
    std::fs::write(root.join("src/lib.rs"), "pub fn price() {}\n")
        .map_err(|err| err.to_string())?;
    git_ok(&root, &["-c", "init.templateDir=", "init", "-q"])?;
    git_ok(&root, &["config", "user.email", "ripr@example.invalid"])?;
    git_ok(&root, &["config", "user.name", "RIPR Test"])?;
    git_ok(&root, &["config", "commit.gpgSign", "false"])?;
    git_ok(&root, &["add", "."])?;
    git_ok(&root, &["commit", "-qm", "base"])?;
    let inline = proposed_readiness(NewTestKind::InlineUnit, "src/lib.rs");

    // Clean control: the committed proposed target is not held.
    assert_eq!(held_inline_target(&root, &inline), None);

    std::fs::write(root.join("src/lib.rs"), "pub fn price() { }\n")
        .map_err(|err| err.to_string())?;
    assert_eq!(
        held_inline_target(&root, &inline).as_deref(),
        Some("src/lib.rs")
    );
    // Not an inline production target: integration proposals live in tests/.
    let integration = proposed_readiness(NewTestKind::Integration, "tests/price.rs");
    assert_eq!(held_inline_target(&root, &integration), None);
    let mut missing = proposed_readiness(NewTestKind::InlineUnit, "src/lib.rs");
    missing.target_selection = RepairTargetSelection::Missing;
    assert_eq!(held_inline_target(&root, &missing), None);
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

pub(crate) fn gate_entry(
    class: crate::analysis::seams::SeamGripClass,
    related: Vec<crate::analysis::test_grip_evidence::RelatedTestGrip>,
) -> crate::analysis::ClassifiedSeam {
    use crate::analysis::seams::{ExpectedSink, RepoSeam, RequiredDiscriminator, SeamKind};
    use crate::domain::{Confidence, StageEvidence, StageState};
    let stage = || StageEvidence::new(StageState::Yes, Confidence::Medium, "test stage");
    let seam = RepoSeam::new(
        "src/pricing.rs",
        "pricing::discounted_total",
        SeamKind::PredicateBoundary,
        42,
        88,
        "amount >= discount_threshold",
        RequiredDiscriminator::BoundaryValue {
            description: "amount >= discount_threshold".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    let seam_id = seam.id().clone();
    crate::analysis::ClassifiedSeam {
        seam,
        evidence: crate::analysis::test_grip_evidence::TestGripEvidence {
            seam_id,
            related_tests: related.into_iter().map(std::sync::Arc::new).collect(),
            reach: stage(),
            unresolved_reach_limit: None,
            activate: stage(),
            propagate: stage(),
            observe: stage(),
            discriminate: stage(),
            observed_values: Vec::new(),
            missing_discriminators: Vec::new(),
            new_test_target: None,
            statically_contradicted_related_tests: 0,
            repair_target_spelled_function_names: BTreeMap::new(),
        },
        class,
    }
}

pub(crate) fn weak_related_test() -> crate::analysis::test_grip_evidence::RelatedTestGrip {
    crate::analysis::test_grip_evidence::RelatedTestGrip {
        assertion_targets_non_function: None,
        test_name: "at_threshold_runs".to_string(),
        file: std::path::PathBuf::from("tests/pricing.rs"),
        line: 12,
        test_target: None,
        oracle_kind: crate::domain::OracleKind::RelationalCheck,
        oracle_strength: crate::domain::OracleStrength::Weak,
        evidence_summary: "relational assertion".to_string(),
        relation_reason: crate::domain::RelationReason::DirectOwnerCall,
        relation_confidence: crate::analysis::test_grip_evidence::RelationConfidence::High,
    }
}

fn other_arm_pin_related_test() -> crate::analysis::test_grip_evidence::RelatedTestGrip {
    crate::analysis::test_grip_evidence::RelatedTestGrip {
        assertion_targets_non_function: None,
        test_name: "pins_the_err_arm".to_string(),
        file: std::path::PathBuf::from("tests/pricing.rs"),
        line: 12,
        test_target: None,
        oracle_kind: crate::domain::OracleKind::ExactErrorVariant,
        oracle_strength: crate::domain::OracleStrength::None,
        evidence_summary:
            "exact error-variant assertion on a different arm than this seam's returned value"
                .to_string(),
        relation_reason: crate::domain::RelationReason::DirectOwnerCall,
        relation_confidence: crate::analysis::test_grip_evidence::RelationConfidence::High,
    }
}

/// #11401: the check run happens at most once, only when an open seam on
/// the changed lines could be closed by it, and a check that cannot run
/// leaves every refusal exactly as the seam producer made it.
#[test]
fn check_runs_only_when_it_could_close_a_start_and_a_failed_run_changes_nothing() {
    use crate::analysis::seams::SeamGripClass;
    let open = gate_entry(
        SeamGripClass::ReachableUnrevealed,
        vec![weak_related_test()],
    );
    let classified = vec![open];
    let refusal = || Some((RefusalKind::RouteNotReady, "not ready".to_string()));
    let base = || vec![(&classified[0], refusal())];
    let runs = std::cell::Cell::new(0usize);
    let counted = |findings: Option<Vec<crate::domain::Finding>>| {
        runs.set(runs.get() + 1);
        findings
    };
    // Could close and on the change, but check cannot run: unchanged.
    let kept = notice_what_check_notices(base(), &classified, |_| true, |_| true, || counted(None));
    assert_eq!(runs.get(), 1);
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].1, refusal());
    // Check ran and found nothing exposed: unchanged.
    let kept = notice_what_check_notices(
        base(),
        &classified,
        |_| true,
        |_| true,
        || counted(Some(Vec::new())),
    );
    assert_eq!(runs.get(), 2);
    assert_eq!(kept[0].1, refusal());
    // The cheap pre-test says no: check is never run.
    let kept = notice_what_check_notices(
        base(),
        &classified,
        |_| true,
        |_| false,
        || counted(Some(Vec::new())),
    );
    // Off the change: check is never run.
    let kept_off = notice_what_check_notices(
        base(),
        &classified,
        |_| false,
        |_| true,
        || counted(Some(Vec::new())),
    );
    assert_eq!(runs.get(), 2, "neither case may run check");
    assert_eq!(kept[0].1, refusal());
    assert_eq!(kept_off[0].1, refusal());
    // Already gripped: nothing is open, so check is never run.
    let gripped = vec![(
        &classified[0],
        Some((RefusalKind::AlreadyGripped, "gripped".to_string())),
    )];
    let _ = notice_what_check_notices(
        gripped,
        &classified,
        |_| true,
        |_| true,
        || counted(Some(Vec::new())),
    );
    assert_eq!(runs.get(), 2);
}

/// #12861: all candidates dropped as already noticed is nothing to do, not
/// "write that test by hand".
#[test]
fn closure_outcome_says_nothing_to_do_when_everything_was_noticed() {
    use NoEligibleChange::*;
    assert_eq!(
        change_after_closure(Other, false, false, true),
        AlreadyChecked
    );
    assert_eq!(change_after_closure(Other, false, true, true), OpenOnChange);
    assert_eq!(change_after_closure(Other, true, false, true), OpenOnChange);
    assert_eq!(change_after_closure(Other, false, false, false), Other);
    assert_eq!(
        change_after_closure(OpenOnChange, false, false, true),
        OpenOnChange
    );
    assert_eq!(
        change_after_closure(AlreadyChecked, false, false, true),
        AlreadyChecked
    );
}

/// #12831: the noticed-by-check screen and the recommended-start
/// narrowing share one check run per `resolve_repair_start`.
#[test]
fn both_check_consumers_share_one_check_run() {
    let runs = std::cell::Cell::new(0usize);
    let shared = std::cell::LazyCell::new(|| {
        runs.set(runs.get() + 1);
        Some(Vec::<crate::domain::Finding>::new())
    });
    let classified: Vec<crate::analysis::ClassifiedSeam> = Vec::new();
    let _ = notice_what_check_notices(
        Vec::new(),
        &classified,
        |_| true,
        |_| true,
        || shared.as_ref().cloned(),
    );
    // Nothing was open, so the first consumer never asked for check.
    assert_eq!(runs.get(), 0);
    assert!(shared.as_ref().is_some());
    assert!(shared.as_ref().is_some());
    assert_eq!(runs.get(), 1, "two reads, one run");
    // A run that cannot answer is not retried either.
    let none_runs = std::cell::Cell::new(0usize);
    let failing = std::cell::LazyCell::new(|| {
        none_runs.set(none_runs.get() + 1);
        None::<u8>
    });
    assert!(failing.as_ref().is_none() && failing.as_ref().is_none());
    assert_eq!(none_runs.get(), 1);
}

/// #15278: the reverse screen only ever opens a changed gripped seam,
/// and only on check's non-exposed reading of it (or when check cannot
/// run); its reason does not depend on the order of check's findings.
#[test]
fn reopen_opens_only_changed_gripped_seams_check_reads_open() -> Result<(), String> {
    use crate::analysis::seams::SeamGripClass;
    use crate::domain::{ExposureClass, Finding};
    let classified = vec![gate_entry(
        SeamGripClass::StronglyGripped,
        vec![weak_related_test()],
    )];
    let gripped = || {
        vec![(
            &classified[0],
            Some((RefusalKind::AlreadyGripped, "gripped".to_string())),
        )]
    };
    let finding = |class: ExposureClass| -> Finding {
        let mut finding = crate::app::repair_card_handoff::tests::producer_gap_finding(
            "probe:src_pricing.rs:88:predicate",
            "gap:rust:src/pricing.rs:pricing::discounted_total:predicate_boundary:predicate:amount==discount_threshold",
            "src/pricing.rs",
            "pricing::discounted_total",
            "predicate",
        );
        finding.probe.location = crate::domain::SourceLocation::new("src/pricing.rs", 88, 5);
        finding.class = class;
        finding
    };
    // Fixture check: the synthetic finding binds the seam through the
    // shared join, so the cases below exercise the real binding.
    assert!(
        crate::app::repair_card_handoff::finding_names_seam_by_location(
            &finding(ExposureClass::WeaklyExposed),
            &classified[0],
            &classified,
        ),
        "the synthetic finding must bind the gripped seam"
    );
    let kind = |refusals: &[(
        &crate::analysis::ClassifiedSeam,
        Option<(RefusalKind, String)>,
    )]| { refusals[0].1.clone() };
    let runs = std::cell::Cell::new(0usize);
    let counted = |findings: Option<Vec<Finding>>| {
        runs.set(runs.get() + 1);
        findings
    };
    // Off the change: untouched, and check never runs.
    let kept = reopen_gripped_that_check_reads_open(
        gripped(),
        &classified,
        |_| false,
        || counted(Some(vec![finding(ExposureClass::WeaklyExposed)])),
    );
    assert_eq!(runs.get(), 0);
    assert_eq!(kind(&kept), gripped()[0].1);
    // An open (not gripped) seam is never touched, and check never runs.
    let open = vec![(
        &classified[0],
        Some((RefusalKind::RouteNotReady, "not ready".to_string())),
    )];
    let kept = reopen_gripped_that_check_reads_open(
        open,
        &classified,
        |_| true,
        || counted(Some(Vec::new())),
    );
    assert_eq!(runs.get(), 0);
    assert_eq!(
        kind(&kept),
        Some((RefusalKind::RouteNotReady, "not ready".to_string()))
    );
    // Check reads the seam exposed, or binds nothing: still gripped.
    for findings in [vec![finding(ExposureClass::Exposed)], Vec::new()] {
        let kept = reopen_gripped_that_check_reads_open(
            gripped(),
            &classified,
            |_| true,
            || counted(Some(findings)),
        );
        assert_eq!(kind(&kept), gripped()[0].1);
    }
    // Check cannot run: opened, with a reason that claims nothing of check.
    let kept =
        reopen_gripped_that_check_reads_open(gripped(), &classified, |_| true, || counted(None));
    assert_eq!(
        kind(&kept),
        Some((
            RefusalKind::Unverified,
            CHECK_UNAVAILABLE_REASON.to_string()
        ))
    );
    // Weak beside exposed on one seam: opened with check's weak reading.
    let kept = reopen_gripped_that_check_reads_open(
        gripped(),
        &classified,
        |_| true,
        || {
            counted(Some(vec![
                finding(ExposureClass::Exposed),
                finding(ExposureClass::WeaklyExposed),
            ]))
        },
    );
    let Some((RefusalKind::RouteNotReady, reason)) = kind(&kept) else {
        return Err(format!(
            "a weak reading must open the seam: {:?}",
            kind(&kept)
        ));
    };
    assert!(
        reason.starts_with("`ripr check` reads this changed code as weak"),
        "{reason}"
    );
    // A static limit alone opens it with the limit's reason.
    let kept = reopen_gripped_that_check_reads_open(
        gripped(),
        &classified,
        |_| true,
        || counted(Some(vec![finding(ExposureClass::StaticUnknown)])),
    );
    assert_eq!(
        kind(&kept),
        Some((RefusalKind::RouteNotReady, CHECK_UNKNOWN_REASON.to_string()))
    );
    // A gap leads over a static limit whatever check's order.
    for findings in [
        vec![
            finding(ExposureClass::StaticUnknown),
            finding(ExposureClass::WeaklyExposed),
        ],
        vec![
            finding(ExposureClass::WeaklyExposed),
            finding(ExposureClass::StaticUnknown),
        ],
    ] {
        let kept = reopen_gripped_that_check_reads_open(
            gripped(),
            &classified,
            |_| true,
            || counted(Some(findings)),
        );
        let Some((RefusalKind::RouteNotReady, reason)) = kind(&kept) else {
            return Err(format!("a gap must open the seam: {:?}", kind(&kept)));
        };
        assert!(reason.contains("as weak"), "{reason}");
    }
    Ok(())
}

fn candidate(id: &str) -> (String, RepairCandidateNote) {
    (
        id.to_string(),
        RepairCandidateNote {
            location: "src/lib.rs:2".to_string(),
            code: "x".to_string(),
            test_need: "a test",
            command: format!("ripr repair {id}"),
            column: None,
        },
    )
}

/// #13636: the seam route refuses a commit step in exactly the states the
/// gap-bound route refuses one: revisions unknown, a committed-only run,
/// or unanalyzed working-tree changes. Each branch is exercised alone.
#[test]
fn seam_commit_step_refuses_when_the_run_did_not_analyze_the_dirt() {
    let revisions = |working_tree| crate::analysis::AnalyzedRevisions {
        base_ref: "HEAD".to_string(),
        base_commit: Some("a".repeat(40)),
        merge_base_commit: None,
        loaded_diff_origin: None,
        head_commit: Some("b".repeat(40)),
        working_tree,
        ..Default::default()
    };
    let output = |analyzed_revisions, unanalyzed_working_tree| crate::app::CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        owner_opt_outs: Vec::new(),
        file_fact_cache: None,
        outside_root_changes: None,
        schema_version: "0.2".to_string(),
        tool: "ripr".to_string(),
        mode: crate::app::Mode::Fast,
        root: std::path::PathBuf::from("."),
        base: None,
        summary: crate::domain::Summary::default(),
        findings: Vec::new(),
        preview_language_advisories: Vec::new(),
        language_runs: Vec::new(),
        no_scope_provided: false,
        unanalyzed_working_tree,
        untracked_working_tree_source_paths: Vec::new(),
        ignored_working_tree_source_paths: Vec::new(),
        unlinked_python_tests: None,
        suppression: None,
        analysis_outcome: None,
        partial_scope: None,
        analyzed_revisions,
    };
    let dirty = vec!["../src/lib.rs".to_string()];
    let analyzed = output(Some(revisions(true)), false);
    assert_eq!(seam_commit_step_refusal(&analyzed, &dirty), None);
    assert_eq!(
        seam_commit_step_refusal(&output(Some(revisions(false)), true), &[]),
        None,
        "nothing dirty means no commit step to withhold"
    );
    assert_eq!(
        seam_commit_step_refusal(&output(None, false), &dirty),
        Some(crate::app::navigation::RepairRouteRefusal::PatchHasNoRevisions)
    );
    assert_eq!(
        seam_commit_step_refusal(&output(Some(revisions(false)), false), &dirty),
        Some(
            crate::app::navigation::RepairRouteRefusal::SeamRouteUnavailable {
                reason: "the committed-only check excluded dirty tracked files; commit or restore them before rerunning"
            }
        )
    );
    assert_eq!(
        seam_commit_step_refusal(&output(Some(revisions(true)), true), &dirty),
        Some(
            crate::app::navigation::RepairRouteRefusal::SeamRouteUnavailable {
                reason: "the working tree contains source or test changes that were not analyzed"
            }
        )
    );
}

/// #12831: check's pick narrows the choice only when it is an eligible
/// seam with no held inline target.
#[test]
fn check_pick_narrows_only_when_eligible_and_committed() {
    use crate::app::{CheckRepairRoute, RepairRoute};
    let candidates = vec![candidate("aaa"), candidate("bbb")];
    let route = |seam: &str, uncommitted: Option<&str>| {
        CheckRepairRoute::Route(RepairRoute {
            finding_id: "f".to_string(),
            seam_id: seam.to_string(),
            uncommitted_target: uncommitted.map(str::to_string),
            uncommitted_files: Vec::new(),
        })
    };
    assert_eq!(
        recommended_seam(route("bbb", None), &candidates),
        Some("bbb".to_string())
    );
    // Check's pick is not among the eligible seams: prompt kept.
    assert_eq!(recommended_seam(route("zzz", None), &candidates), None);
    // Check's pick needs a commit first: prompt kept.
    assert_eq!(
        recommended_seam(route("bbb", Some("src/lib.rs")), &candidates),
        None
    );
    assert_eq!(
        recommended_seam(CheckRepairRoute::Silent, &candidates),
        None
    );
}

/// #11401: the pre-test needs a second package and a top-level `pub fn`
/// of a library root; a single-package repository never passes.
#[test]
fn the_pre_test_needs_another_package_and_a_nameable_public_function() -> Result<(), String> {
    use crate::analysis::seams::{ExpectedSink, RepoSeam, RequiredDiscriminator, SeamKind};
    let root = std::env::temp_dir().join(format!("ripr-crate-pretest-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("wscore/src")).map_err(|e| e.to_string())?;
    let entry_for = |file: &str, owner: &str| {
        let seam = RepoSeam::new(
            file,
            owner,
            SeamKind::PredicateBoundary,
            2,
            2,
            "price >= 100",
            RequiredDiscriminator::BoundaryValue {
                description: "price >= 100".to_string(),
            },
            ExpectedSink::ReturnValue,
        );
        let mut entry = gate_entry(
            crate::analysis::seams::SeamGripClass::ReachableUnrevealed,
            Vec::new(),
        );
        entry.seam = seam;
        entry
    };
    std::fs::write(
        root.join("wscore/src/lib.rs"),
        "pub fn discount(price: u32) -> u32 {\n    price\n}\nfn hidden(price: u32) -> u32 {\n    price\n}\n",
    )
    .map_err(|e| e.to_string())?;
    let both = vec!["app/".to_string(), "wscore/".to_string()];
    let alone = vec!["wscore/".to_string()];
    let public = entry_for("wscore/src/lib.rs", "discount");
    let private = entry_for("wscore/src/lib.rs", "hidden");
    assert!(call_may_cross_a_crate(&root, &public, &both));
    assert!(!call_may_cross_a_crate(&root, &public, &alone));
    // A virtual workspace root (empty prefix) is a manifest besides the
    // owner's own; so is a nested one.
    assert!(call_may_cross_a_crate(
        &root,
        &public,
        &["".to_string(), "wscore/".to_string()]
    ));
    assert!(call_may_cross_a_crate(
        &root,
        &public,
        &["wscore/".to_string(), "fuzz/".to_string()]
    ));
    assert!(!call_may_cross_a_crate(&root, &private, &both));
    // A module file of the library, an inline module's function, and a
    // binary target.
    std::fs::create_dir_all(root.join("wscore/src/pricing")).map_err(|e| e.to_string())?;
    std::fs::write(
        root.join("wscore/src/pricing/rules.rs"),
        "pub fn discount(price: u32) -> u32 {\n    price\n}\n",
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(
        root.join("wscore/src/main.rs"),
        "pub fn discount(price: u32) -> u32 {\n    price\n}\n",
    )
    .map_err(|e| e.to_string())?;
    assert!(call_may_cross_a_crate(
        &root,
        &entry_for("wscore/src/pricing/rules.rs", "discount"),
        &both
    ));
    assert!(!call_may_cross_a_crate(
        &root,
        &entry_for("wscore/src/pricing/rules.rs", "discount"),
        &["wscore/".to_string()]
    ));
    assert!(!call_may_cross_a_crate(
        &root,
        &entry_for("wscore/src/main.rs", "discount"),
        &both
    ));
    assert!(declares_public_fn(
        "pub unsafe fn discount(p: u32)",
        "discount"
    ));
    assert!(declares_public_fn(
        "pub const unsafe fn discount<T>()",
        "discount"
    ));
    assert!(declares_public_fn(
        "pub extern \"C\" fn discount()",
        "discount"
    ));
    assert!(declares_public_fn("pub async fn discount()", "discount"));
    assert!(declares_public_fn("pub\tfn discount()", "discount"));
    assert!(declares_public_fn("pub\tconst\tfn\tdiscount()", "discount"));
    assert!(!declares_public_fn("pubfn discount()", "discount"));
    assert!(!declares_public_fn("pub fndiscount()", "discount"));
    assert!(!declares_public_fn("pub(crate) fn discount()", "discount"));
    assert!(!declares_public_fn("pub fn discounted()", "discount"));
    assert!(!declares_public_fn("fn discount()", "discount"));
    // A seam file spelled absolute under the root reads as its relative
    // form: the owner's own manifest is not "another" one.
    let absolute = root
        .join("wscore/src/lib.rs")
        .to_string_lossy()
        .into_owned();
    std::fs::write(
        root.join("wscore/src/lib.rs"),
        "pub fn discount(price: u32) -> u32 {\n    price\n}\n",
    )
    .map_err(|e| e.to_string())?;
    assert!(call_may_cross_a_crate(
        &root,
        &entry_for(&absolute, "discount"),
        &both
    ));
    assert!(!call_may_cross_a_crate(
        &root,
        &entry_for(&absolute, "discount"),
        &alone
    ));
    // A root spelled differently from the seam path (relative here)
    // cannot be stripped: the pre-test then keeps the full path as the
    // package directory, which can only answer "may cross" (fail-safe),
    // never wrongly "cannot".
    assert!(call_may_cross_a_crate(
        Path::new("relative-root"),
        &entry_for(&absolute, "discount"),
        &alone
    ));
    assert!(!call_may_cross_a_crate(
        &root,
        &entry_for("wscore/examples/lib.rs", "discount"),
        &both
    ));
    std::fs::write(
        root.join("wscore/src/lib.rs"),
        "pub mod pricing {\n    pub fn inner(price: u32) -> u32 {\n        price\n    }\n}\n",
    )
    .map_err(|e| e.to_string())?;
    assert!(call_may_cross_a_crate(
        &root,
        &entry_for("wscore/src/lib.rs", "inner"),
        &both
    ));
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

/// #8766: a weakly gripped seam whose route is not ready is refused by
/// the shared gate, the related test is named for the by-hand work, and
/// the withheld note replaces a start command. The admitted-seam control
/// (a restart still printed) lives in the facade integration test.
#[test]
fn route_not_ready_seam_is_refused_with_the_related_test_named() -> Result<(), String> {
    use crate::analysis::seams::SeamGripClass;
    let config = crate::config::RiprConfig::default();
    let policy = AgentBriefPolicy::from_config(&config);
    let root = Path::new("/repo");

    let not_ready = gate_entry(SeamGripClass::WeaklyGripped, vec![weak_related_test()]);
    assert!(
        !repair_packet_eligibility(&not_ready).eligible(),
        "precondition: the producer flip must refuse this seam"
    );
    let refusal = repair_start_refusal_for_entry(root, &not_ready, policy)
        .ok_or("the shared gate must refuse a route that is not ready")?;
    // #9604: the verdict now names the evidence the route still needs.
    assert!(
        refusal
            .reason
            .starts_with("repair route not ready (missing evidence: "),
        "{}",
        refusal.reason
    );
    assert_eq!(
        refusal.related_test.as_deref(),
        Some("`at_threshold_runs` (tests/pricing.rs:12)")
    );
    let note = repair_start_withheld_note("/repo", "seam-1", &refusal);
    assert!(
        note.contains("strengthening the oracle of the related test `at_threshold_runs`")
            && note.contains("by hand")
            && !note.contains("--phase before"),
        "{note}"
    );
    // #17339: after an ended attempt, the work names the test it added, not
    // the caged existing test, and the recheck carries an explicit base.
    let ended = RepairStartRefusal {
        edited_test: Some("tests/pricing.rs".to_string()),
        recheck_base: None,
        ..refusal
    };
    let ended_note = repair_start_withheld_note("/repo", "seam-1", &ended);
    assert!(
        ended_note.contains("the test you added (`tests/pricing.rs`)")
            && ended_note.contains("leaving the existing tests unchanged")
            && ended_note.contains("--base <commit before your source change>")
            && !ended_note.contains("at_threshold_runs"),
        "{ended_note}"
    );
    // A gap-bound attempt recorded its diff base: the recheck names it.
    let gap_bound = RepairStartRefusal {
        recheck_base: Some("abc123".to_string()),
        ..ended
    };
    let gap_note = repair_start_withheld_note("/repo", "seam-1", &gap_bound);
    assert!(
        gap_note.contains("ripr check --root /repo --base abc123")
            && !gap_note.contains("<commit before your source change>"),
        "{gap_note}"
    );

    // An already-gripped seam is refused with the exposed wording and,
    // having no related test, points at adding one by hand.
    let gripped = gate_entry(SeamGripClass::StronglyGripped, Vec::new());
    let gripped_refusal = repair_start_refusal_for_entry(root, &gripped, policy)
        .ok_or("an already gripped seam has no gap to repair")?;
    assert!(
        gripped_refusal.reason.contains("already check it"),
        "{}",
        gripped_refusal.reason
    );
    assert_eq!(gripped_refusal.related_test, None);
    assert_eq!(gripped_refusal.kind, RefusalKind::AlreadyGripped);
    // An already-gripped seam has no gap: the note must not send the
    // reader to strengthen anything by hand, and says it is a static
    // reading rather than a runtime result.
    let no_test_note = repair_start_withheld_note("/repo", "seam-2", &gripped_refusal);
    assert!(
        no_test_note.contains("already check it")
            && no_test_note.contains("static reading")
            && no_test_note.contains("not a runtime-verified result")
            && !no_test_note.contains("by hand")
            && !no_test_note.contains("--phase before"),
        "{no_test_note}"
    );
    // A refusal that is neither already-gripped nor route-not-ready
    // (here a policy-style reason) is stated as is, with no by-hand claim.
    let other = RepairStartRefusal {
        reason: "not a headline repair target".to_string(),
        related_test: None,
        edited_test: None,
        recheck_base: None,
        kind: RefusalKind::Other,
    };
    let other_note = repair_start_withheld_note("/repo", "seam-3", &other);
    assert!(
        other_note.contains("not a headline repair target") && !other_note.contains("by hand"),
        "{other_note}"
    );
    Ok(())
}

#[test]
fn repair_start_refusal_withholds_a_lone_different_arm_pin_as_related_test() -> Result<(), String> {
    use crate::analysis::seams::SeamGripClass;
    let config = crate::config::RiprConfig::default();
    let policy = AgentBriefPolicy::from_config(&config);
    let root = Path::new("/repo");
    let pin_only = gate_entry(
        SeamGripClass::WeaklyGripped,
        vec![other_arm_pin_related_test()],
    );
    let refusal = repair_start_refusal_for_entry(root, &pin_only, policy)
        .ok_or("the shared gate must refuse a route that is not ready")?;
    assert_eq!(refusal.related_test, None);

    let pin_and_weak = gate_entry(
        SeamGripClass::WeaklyGripped,
        vec![other_arm_pin_related_test(), weak_related_test()],
    );
    let refusal = repair_start_refusal_for_entry(root, &pin_and_weak, policy)
        .ok_or("the shared gate must refuse a route that is not ready")?;
    assert_eq!(
        refusal.related_test.as_deref(),
        Some("`at_threshold_runs` (tests/pricing.rs:12)")
    );
    Ok(())
}

/// #11111 burn-down: an opaque seam names what ripr could not establish;
/// a class with its own policy reason keeps the generic label. The
/// `*_unknown` classes are headline classes and never take this branch.
#[test]
fn opaque_refusal_names_what_could_not_be_established() -> Result<(), String> {
    use crate::analysis::seams::SeamGripClass;
    let config = crate::config::RiprConfig::default();
    let policy = AgentBriefPolicy::from_config(&config);
    let root = Path::new("/repo");
    let opaque = repair_start_refusal_for_entry(
        root,
        &gate_entry(SeamGripClass::Opaque, Vec::new()),
        policy,
    )
    .ok_or("an opaque seam must be refused")?;
    if opaque.reason != OPAQUE_SPOT_REASON || opaque.kind != RefusalKind::Other {
        return Err(format!("opaque refusal changed: {}", opaque.reason));
    }
    let intentional = repair_start_refusal_for_entry(
        root,
        &gate_entry(SeamGripClass::Intentional, Vec::new()),
        policy,
    )
    .ok_or("an intentional seam must be refused")?;
    if intentional.reason.contains("could not establish") {
        return Err(format!(
            "only an opaque seam names what could not be established: {}",
            intentional.reason
        ));
    }
    for class in [
        SeamGripClass::ActivationUnknown,
        SeamGripClass::PropagationUnknown,
        SeamGripClass::ObservationUnknown,
        SeamGripClass::DiscriminationUnknown,
    ] {
        if !class.is_headline_eligible() {
            return Err(format!("{class:?} must stay a headline class"));
        }
    }
    Ok(())
}

/// #8766: where the gate cannot decide it does not admit by default: an
/// unreadable inventory, a seam the inventory no longer names (stale seam
/// ids) and a seam beyond a truncated inventory are all *unverified*
/// refusals whose note prints no start command.
#[test]
fn undecidable_seams_are_unverified_not_admitted() -> Result<(), String> {
    use crate::analysis::seams::SeamGripClass;
    let root = Path::new("/repo");
    let unverified = |state: &GateState, seam: &str| {
        check_state(root, state, seam, false)
            .filter(|refusal| refusal.kind == RefusalKind::Unverified)
            .ok_or_else(|| format!("seam `{seam}` must be unverified, not admitted"))
    };

    let unavailable = GateState::Unavailable("the seam inventory could not be built (boom)".into());
    let refusal = unverified(&unavailable, "seam-1")?;
    let note = repair_start_withheld_note("/repo", "seam-1", &refusal);
    assert!(
        note.contains("could not verify")
            && note.contains("boom")
            && !note.contains("--phase before"),
        "{note}"
    );

    let truncated = GateState::Loaded {
        config: Box::default(),
        classified: Vec::new(),
        truncated: true,
    };
    assert!(
        unverified(&truncated, "seam-1")?
            .reason
            .contains("truncated")
    );
    // A seam the truncated inventory does name is still unverified: the
    // explicit-subject resolver refuses every start from such an inventory.
    let in_truncated = gate_entry(SeamGripClass::WeaklyGripped, vec![weak_related_test()]);
    let in_truncated_id = in_truncated.seam.id().as_str().to_string();
    let truncated_known = GateState::Loaded {
        config: Box::default(),
        classified: vec![in_truncated],
        truncated: true,
    };
    assert!(
        unverified(&truncated_known, &in_truncated_id)?
            .reason
            .contains("truncated")
    );

    let not_ready = gate_entry(SeamGripClass::WeaklyGripped, vec![weak_related_test()]);
    let known = not_ready.seam.id().as_str().to_string();
    let loaded = GateState::Loaded {
        config: Box::default(),
        classified: vec![not_ready],
        truncated: false,
    };
    assert!(
        unverified(&loaded, "stale-seam-id")?
            .reason
            .contains("no longer names this gap")
    );
    // A seam the inventory does name gets the gate's own verdict, not
    // the unverified one.
    let refused = check_state(root, &loaded, &known, false).ok_or("known seam must be refused")?;
    assert_eq!(refused.kind, RefusalKind::RouteNotReady);
    assert!(
        refused
            .reason
            .starts_with("repair route not ready (missing evidence: "),
        "{}",
        refused.reason
    );
    Ok(())
}

/// Only the uncommitted-target hold is one that undoing a change lifts.
#[test]
fn held_by_uncommitted_target_reads_only_the_held_inline_reason() {
    let refusal = |reason: String| RepairStartRefusal {
        reason,
        related_test: None,
        edited_test: None,
        recheck_base: None,
        kind: RefusalKind::Other,
    };
    assert!(refusal(held_inline_reason("src/lib.rs")).held_by_uncommitted_target());
    assert!(!refusal(GRIPPED_SPOT_REASON.to_string()).held_by_uncommitted_target());
    assert!(!refusal(NO_TEST_TARGET_REASON.to_string()).held_by_uncommitted_target());
}

/// #14084: the gate words the first unknown or opaque stage of a seam the
/// agent brief withholds, and the brief's predicate (not this wording)
/// makes the decision.
#[test]
fn evidence_limited_reason_names_the_first_unclear_stage() {
    use crate::analysis::seams::SeamGripClass;
    use crate::domain::{Confidence, StageEvidence, StageState};
    let config = crate::config::RiprConfig::default();
    let policy = AgentBriefPolicy::from_config(&config);
    let unclear = |state| StageEvidence::new(state, Confidence::Low, "test stage");

    let clear = gate_entry(
        SeamGripClass::ReachableUnrevealed,
        vec![weak_related_test()],
    );
    assert!(!crate::app::agent_brief::agent_brief_withholds(
        &clear, policy
    ));

    let mut propagate = gate_entry(
        SeamGripClass::ReachableUnrevealed,
        vec![weak_related_test()],
    );
    propagate.evidence.propagate = unclear(StageState::Unknown);
    assert!(crate::app::agent_brief::agent_brief_withholds(
        &propagate, policy
    ));
    assert_eq!(
        evidence_limited_reason(&propagate),
        "ripr does not start an automatic repair here because it cannot tell from reading the code whether the changed value reaches a result a test can check; write the test by hand"
    );

    // The earliest unclear stage is the one named.
    let mut observe = gate_entry(
        SeamGripClass::ReachableUnrevealed,
        vec![weak_related_test()],
    );
    observe.evidence.observe = unclear(StageState::Opaque);
    observe.evidence.discriminate = unclear(StageState::Unknown);
    assert!(
        evidence_limited_reason(&observe).contains(
            "it cannot tell from reading the code whether a test reads the changed result;"
        ),
        "{}",
        evidence_limited_reason(&observe)
    );
}

/// An opaque seam is still refused (class and eligibility unchanged), but
/// the refusal names the candidate test ripr found instead of ending at
/// "no automatic repair for this kind of finding".
#[test]
fn opaque_reach_refusal_names_the_candidate_test() -> Result<(), String> {
    use crate::analysis::seams::SeamGripClass;
    use crate::domain::{Confidence, StageEvidence, StageState};
    let config = crate::config::RiprConfig::default();
    let policy = AgentBriefPolicy::from_config(&config);
    let root = Path::new("/repo");

    let mut unresolved = gate_entry(SeamGripClass::Opaque, Vec::new());
    unresolved.evidence.reach = StageEvidence::new(
        StageState::Opaque,
        Confidence::Low,
        "Reach unresolved (rust_transitive_reach_unresolved): `doc - new (line 9)` (src/lib.rs:9) calls `new`, which may lead to `price` through a call path ripr does not fully trace; no gap is reported",
    );
    let refusal = repair_start_refusal_for_entry(root, &unresolved, policy)
        .ok_or("an opaque seam must still be refused")?;
    assert!(
        refusal
            .reason
            .contains("`doc - new (line 9)` (src/lib.rs:9) calls `new`")
            && refusal.reason.starts_with(
                "ripr does not start an automatic repair here because it could not establish which test runs this code: "
            )
            && refusal.reason.contains("Check by hand")
            && !refusal.reason.contains("rust_transitive_reach_unresolved")
            && !refusal.reason.contains("no gap is reported"),
        "{}",
        refusal.reason
    );

    let mut weak = gate_entry(SeamGripClass::Opaque, vec![weak_related_test()]);
    weak.evidence.reach =
        StageEvidence::new(StageState::Weak, Confidence::Low, "nearby tests only");
    let refusal = repair_start_refusal_for_entry(root, &weak, policy)
        .ok_or("an opaque seam must still be refused")?;
    assert!(
        refusal.reason.contains("a related test is"),
        "{}",
        refusal.reason
    );

    // Macro and trait-dispatch summaries do not leak their own wording.
    let mut macro_reach = gate_entry(SeamGripClass::Opaque, vec![weak_related_test()]);
    macro_reach.evidence.reach = StageEvidence::new(
        StageState::Opaque,
        Confidence::Low,
        "Reach unresolved (rust_macro_reach_unresolved): `t` (a.rs:1) calls `r`, which reaches macro `m!` (b.rs:2) that names `price`; ripr does not expand macros, so no gap is reported",
    );
    let refusal = repair_start_refusal_for_entry(root, &macro_reach, policy)
        .ok_or("an opaque seam must still be refused")?;
    assert!(
        refusal.reason.contains("a related test is")
            && !refusal.reason.contains("no gap is reported")
            && !refusal.reason.contains("macro"),
        "{}",
        refusal.reason
    );
    assert_eq!(refusal.kind, RefusalKind::Other);

    // Negative: weak reach with no related test has nothing to name and
    // keeps the original class label.
    let mut nothing = gate_entry(SeamGripClass::Opaque, Vec::new());
    nothing.evidence.reach = StageEvidence::new(StageState::Weak, Confidence::Low, "x");
    let refusal = repair_start_refusal_for_entry(root, &nothing, policy)
        .ok_or("an opaque seam must still be refused")?;
    assert!(
        !refusal.reason.contains("Check by hand"),
        "{}",
        refusal.reason
    );
    Ok(())
}

/// A seam whose only target blocker is "the owner file has no test
/// module" still names the stub route, because `agent stub` adds that
/// module; any other target blocker keeps the bare label.
#[test]
fn no_test_module_blocker_still_names_the_stub_route() -> Result<(), String> {
    use crate::analysis::new_test_target::{NewTestProposalBlocker, NewTestTargetAdmission};
    use crate::analysis::seams::SeamGripClass;
    let config = crate::config::RiprConfig::default();
    let policy = AgentBriefPolicy::from_config(&config);
    let root = Path::new("/repo");
    let admission = |blocker| NewTestTargetAdmission {
        blocker: Some(blocker),
        ..NewTestTargetAdmission::default()
    };

    let mut no_module = gate_entry(SeamGripClass::Ungripped, Vec::new());
    no_module.evidence.new_test_target = Some(admission(NewTestProposalBlocker::NoTestModule));
    let refusal = repair_start_refusal_for_entry(root, &no_module, policy)
        .ok_or("a seam without a target must be refused")?;
    assert!(
        refusal
            .reason
            .contains("--at src/pricing.rs:88 --kind predicate")
            && refusal.reason.contains("the stub adds one")
            && refusal
                .reason
                .contains("new test proposal blocked: no governed inline cfg-test module"),
        "{}",
        refusal.reason
    );
    // #14308: the route names the stub once, in the same short shape as
    // the return-value route.
    let printed_root = shell_arg(&bound_root(&root.to_string_lossy()));
    assert!(
        refusal.reason.contains(&format!(
            "or run `ripr agent stub --root {printed_root} --at src/pricing.rs:88 --kind predicate` for a fill-in skeleton"
        )) && refusal.reason.ends_with("the stub adds one), then rerun `ripr repair`"),
        "{}",
        refusal.reason
    );

    // Discriminating negatives: a different target blocker names no
    // route and carries no module note.
    let mut other_blocker = gate_entry(SeamGripClass::Ungripped, Vec::new());
    other_blocker.evidence.new_test_target =
        Some(admission(NewTestProposalBlocker::GeneratedOrVendor));
    let bare = repair_start_refusal_for_entry(root, &other_blocker, policy)
        .ok_or("a seam without a target must be refused")?;
    assert!(!bare.reason.contains("--kind predicate"), "{}", bare.reason);
    assert!(
        !bare.reason.contains("no test module yet"),
        "{}",
        bare.reason
    );

    Ok(())
}

/// #11427: an activation-unknown seam with no direct owner call names the
/// closest related test as a by-hand check, without promising a repair.
#[test]
fn owner_call_absent_refusal_names_the_related_test() -> Result<(), String> {
    use crate::analysis::seams::SeamGripClass;
    use crate::domain::RelationReason;
    let config = crate::config::RiprConfig::default();
    let policy = AgentBriefPolicy::from_config(&config);
    let root = Path::new("/repo");
    let summary = "No direct owner call observed for value-insensitive seam";

    let mut affinity = weak_related_test();
    affinity.relation_reason = RelationReason::AssertionTargetAffinity;
    let mut entry = gate_entry(SeamGripClass::ActivationUnknown, vec![affinity]);
    entry.evidence.activate.summary = summary.to_string();
    let refusal = repair_start_refusal_for_entry(root, &entry, policy)
        .ok_or("an activation-unknown seam must be refused")?;
    assert!(
        refusal
            .reason
            .contains("the closest related test is `at_threshold_runs` (tests/pricing.rs:12)")
            && refusal.reason.contains("otherwise write a new test"),
        "{}",
        refusal.reason
    );

    // Negatives: no related test, or a different activate summary, keeps
    // the bare label.
    let mut none = gate_entry(SeamGripClass::ActivationUnknown, Vec::new());
    none.evidence.activate.summary = summary.to_string();
    let bare = repair_start_refusal_for_entry(root, &none, policy)
        .ok_or("an activation-unknown seam must be refused")?;
    assert!(
        !bare.reason.contains("closest related test"),
        "{}",
        bare.reason
    );
    let mut other = gate_entry(SeamGripClass::ActivationUnknown, vec![weak_related_test()]);
    other.evidence.activate.summary = "test stage".to_string();
    let bare = repair_start_refusal_for_entry(root, &other, policy)
        .ok_or("an activation-unknown seam must be refused")?;
    assert!(
        !bare.reason.contains("closest related test"),
        "{}",
        bare.reason
    );
    Ok(())
}

/// #11460: a boundary seam that also misses the owner-call input names the
/// stub route when no related test calls the owner directly (the skeleton's
/// call is that input), and keeps the bare label when one does.
#[test]
fn owner_call_gap_does_not_hide_the_stub_route() {
    use crate::analysis::seams::SeamGripClass;
    let boundary = "producer-owned missing discriminator fact: boundary_value".to_string();
    let activation = "incomplete evidence stage: activation".to_string();
    let missing = vec![boundary, activation];
    let root = RefusalRoot::named(Path::new("/repo"));

    let none = gate_entry(SeamGripClass::ActivationUnknown, Vec::new());
    let reason = route_not_ready_reason(&none, "repair route not ready", &missing, root);
    assert!(
        reason.contains("--at src/pricing.rs:88 --kind predicate")
            && reason.contains("a test input that reaches the changed code"),
        "{reason}"
    );

    // With the guidance trigger set too, only the stub route is printed.
    let mut both = gate_entry(SeamGripClass::ActivationUnknown, vec![weak_related_test()]);
    both.evidence.activate.summary =
        "No direct owner call observed for value-insensitive seam".to_string();
    both.evidence.related_tests = Vec::new();
    let reason = route_not_ready_reason(&both, "repair route not ready", &missing, root);
    assert!(
        reason.contains("--kind predicate") && !reason.contains("closest related test"),
        "{reason}"
    );

    // Negative: a test that already calls the owner means the gap is real.
    let direct = gate_entry(SeamGripClass::WeaklyGripped, vec![weak_related_test()]);
    let reason = route_not_ready_reason(&direct, "repair route not ready", &missing, root);
    assert!(!reason.contains("--kind predicate"), "{reason}");

    // Negative: another missing fact still keeps the bare label.
    let mut more = missing.clone();
    more.push("safe test target".to_string());
    let reason = route_not_ready_reason(&none, "repair route not ready", &more, root);
    assert!(!reason.contains("--kind predicate"), "{reason}");
}

/// #20589: the refusal itself names the missing test link in plain words, not
/// by the producer's two codes.
#[test]
fn route_not_ready_reason_names_the_missing_test_link_plainly() {
    use crate::analysis::seams::SeamGripClass;
    let entry = gate_entry(SeamGripClass::ActivationUnknown, Vec::new());
    let missing = [
        "producer-owned test symbol".to_string(),
        "direct owner relationship".to_string(),
    ];
    let root = RefusalRoot::named(Path::new("/repo"));
    let reason = route_not_ready_reason(&entry, "repair route not ready", &missing, root);
    assert!(
        reason.starts_with(
            "repair route not ready (missing evidence: a test that calls this code directly)"
        ) && !reason.contains("producer-owned")
            && !reason.contains("owner relationship"),
        "{reason}"
    );
}

/// #11466: an opaque seam with no related test still names why the path is
/// unresolved from the reach summary (trait dispatch, macro), without
/// leaking ripr's own "no gap is reported" tail.
#[test]
fn opaque_reach_without_related_tests_quotes_the_dispatch_detail() -> Result<(), String> {
    use crate::analysis::seams::SeamGripClass;
    use crate::domain::{Confidence, StageEvidence, StageState};
    let config = crate::config::RiprConfig::default();
    let policy = AgentBriefPolicy::from_config(&config);
    let root = Path::new("/repo");
    let mut entry = gate_entry(SeamGripClass::Opaque, Vec::new());
    entry.evidence.reach = StageEvidence::new(
        StageState::Opaque,
        Confidence::Low,
        "Reach unresolved (rust_trait_dispatch_unresolved): `fmt` is a trait method of `Comparator`, which operators, formatting and generic calls run without naming it; test `test` (tests/test_autotrait.rs:6) uses `Comparator`. ripr does not trace trait dispatch, so no gap is reported",
    );
    let refusal = repair_start_refusal_for_entry(root, &entry, policy)
        .ok_or("an opaque seam must be refused")?;
    assert!(
        refusal
            .reason
            .contains("`fmt` is a trait method of `Comparator`")
            && refusal.reason.contains("tests/test_autotrait.rs:6")
            && !refusal.reason.contains("no gap is reported")
            && !refusal.reason.contains("does not trace trait dispatch"),
        "{}",
        refusal.reason
    );

    // Negative: a summary that is not an unresolved-reach sentence stays bare.
    let mut bare = gate_entry(SeamGripClass::Opaque, Vec::new());
    bare.evidence.reach = StageEvidence::new(StageState::Opaque, Confidence::Low, "something else");
    let refusal = repair_start_refusal_for_entry(root, &bare, policy)
        .ok_or("an opaque seam must be refused")?;
    assert!(
        !refusal.reason.contains("ripr found that"),
        "{}",
        refusal.reason
    );
    Ok(())
}

/// #11466: a predicate seam whose only blocker is the missing test module
/// names the stub route (it adds the module); another blocker still keeps
/// the bare label.
#[test]
fn module_only_blocker_names_the_predicate_stub_route() -> Result<(), String> {
    use crate::analysis::new_test_target::{NewTestProposalBlocker, NewTestTargetAdmission};
    use crate::analysis::seams::SeamGripClass;
    let root = RefusalRoot::named(Path::new("/repo"));
    let mut entry = gate_entry(SeamGripClass::Ungripped, Vec::new());
    entry.evidence.new_test_target = Some(NewTestTargetAdmission {
        blocker: Some(NewTestProposalBlocker::NoTestModule),
        ..NewTestTargetAdmission::default()
    });
    let blocked = entry
        .evidence
        .new_test_target
        .as_ref()
        .and_then(|admission| admission.missing_reason())
        .ok_or("the module blocker must name a missing reason")?;
    let only_target = vec![
        crate::analysis::repair_route::SAFE_TEST_TARGET_EVIDENCE.to_string(),
        blocked.clone(),
    ];
    let reason = route_not_ready_reason(&entry, "repair route not ready", &only_target, root);
    assert!(
        reason.contains("--at src/pricing.rs:88 --kind predicate")
            && reason.contains("no test module yet"),
        "{reason}"
    );

    // Negative: an unrelated extra fact keeps the bare label.
    let mut more = only_target.clone();
    more.push("incomplete evidence stage: propagation".to_string());
    let reason = route_not_ready_reason(&entry, "repair route not ready", &more, root);
    assert!(!reason.contains("--kind predicate"), "{reason}");

    // Negative: an empty list without the module blocker names no route.
    let plain = gate_entry(SeamGripClass::Ungripped, Vec::new());
    let reason = route_not_ready_reason(&plain, "repair route not ready", &[], root);
    assert!(!reason.contains("--kind predicate"), "{reason}");
    Ok(())
}

/// #11895: when the only missing fact is the test input that reaches the
/// owner and no test calls the owner directly, the stub's own call supplies
/// it, so the predicate stub route is named; a direct caller or a second
/// missing fact keeps it out.
#[test]
fn owner_call_gap_alone_names_the_predicate_stub_route() {
    use crate::analysis::seams::SeamGripClass;
    let root = RefusalRoot::named(Path::new("/repo"));
    let activation = vec!["incomplete evidence stage: activation".to_string()];

    let none = gate_entry(SeamGripClass::ActivationUnknown, Vec::new());
    let reason = route_not_ready_reason(&none, "repair route not ready", &activation, root);
    assert!(
        reason.contains("--at src/pricing.rs:88 --kind predicate"),
        "{reason}"
    );

    // Negatives: a direct caller keeps the gap (the stub would not close
    // it), and another missing fact means the stub alone is not enough.
    let direct = gate_entry(SeamGripClass::ActivationUnknown, vec![weak_related_test()]);
    let reason = route_not_ready_reason(&direct, "repair route not ready", &activation, root);
    assert!(!reason.contains("ripr agent stub"), "{reason}");
    let mut more = activation.clone();
    more.push("incomplete evidence stage: propagation".to_string());
    let reason = route_not_ready_reason(&none, "repair route not ready", &more, root);
    assert!(!reason.contains("ripr agent stub"), "{reason}");
    let mut target = activation.clone();
    target.push(crate::analysis::repair_route::SAFE_TEST_TARGET_EVIDENCE.to_string());
    let reason = route_not_ready_reason(&none, "repair route not ready", &target, root);
    assert!(!reason.contains("ripr agent stub"), "{reason}");
}

/// #11895: the return-value and error-path stubs are named too when the
/// owner-call gap is the only missing fact; a direct caller or a seam kind
/// with no stub kind keeps them out.
#[test]
fn owner_call_gap_alone_names_the_return_and_error_stub_routes() {
    use crate::analysis::seams::{
        ExpectedSink, RepoSeam, RequiredDiscriminator, SeamGripClass, SeamKind,
    };
    let root = RefusalRoot::named(Path::new("/repo"));
    let activation = vec!["incomplete evidence stage: activation".to_string()];
    let build = |kind, required, related: Vec<_>| {
        let mut entry = gate_entry(SeamGripClass::ActivationUnknown, related);
        entry.seam = RepoSeam::new(
            "src/pricing.rs",
            "pricing::discounted_total",
            kind,
            42,
            88,
            "changed value",
            required,
            ExpectedSink::ReturnValue,
        );
        entry
    };
    let ret_required = || RequiredDiscriminator::ReturnValue {
        description: "changed value".to_string(),
    };

    let ret = build(SeamKind::ReturnValue, ret_required(), Vec::new());
    let reason = route_not_ready_reason(&ret, "repair route not ready", &activation, root);
    assert!(
        reason.contains("--at src/pricing.rs:88 --kind return_value"),
        "{reason}"
    );

    let err = build(
        SeamKind::ErrorVariant,
        RequiredDiscriminator::ErrorVariant {
            variant: "Bad".to_string(),
        },
        Vec::new(),
    );
    let reason = route_not_ready_reason(&err, "repair route not ready", &activation, root);
    assert!(reason.contains("--kind error_path"), "{reason}");

    // Negatives: a direct caller keeps the gap, and a second missing fact
    // keeps the stub out.
    let direct = build(
        SeamKind::ReturnValue,
        ret_required(),
        vec![weak_related_test()],
    );
    let reason = route_not_ready_reason(&direct, "repair route not ready", &activation, root);
    assert!(!reason.contains("ripr agent stub"), "{reason}");
    let mut more = activation.clone();
    more.push("incomplete evidence stage: propagation".to_string());
    let reason = route_not_ready_reason(&ret, "repair route not ready", &more, root);
    assert!(!reason.contains("ripr agent stub"), "{reason}");
}

/// #11466: a propagation/observation-unknown seam that a test already runs
/// names that test; a seam no test calls directly, or a class past the
/// unknown stages, stays bare.
#[test]
fn unknown_stage_refusal_names_the_test_that_runs_the_code() {
    use crate::analysis::seams::SeamGripClass;
    let root = RefusalRoot::named(Path::new("/repo"));
    let missing = vec!["incomplete evidence stage: propagation".to_string()];

    let entry = gate_entry(SeamGripClass::PropagationUnknown, vec![weak_related_test()]);
    let reason = route_not_ready_reason(&entry, "repair route not ready", &missing, root);
    assert!(
        reason.contains("`at_threshold_runs` (tests/pricing.rs:12) calls this code"),
        "{reason}"
    );

    // The refusal's own pick wins: a direct owner call listed after a
    // helper call is the one named, and other unknown stages name it too.
    let mut helper = weak_related_test();
    helper.test_name = "via_helper".to_string();
    helper.relation_reason = crate::domain::RelationReason::HelperOwnerCall;
    for class in [
        SeamGripClass::ObservationUnknown,
        SeamGripClass::DiscriminationUnknown,
    ] {
        let both = gate_entry(class, vec![helper.clone(), weak_related_test()]);
        let reason = route_not_ready_reason(&both, "repair route not ready", &missing, root);
        assert!(reason.contains("`at_threshold_runs`"), "{reason}");
        assert!(!reason.contains("`via_helper`"), "{reason}");
    }

    // Negatives: no related test, a non-reaching relation, another class.
    let none = gate_entry(SeamGripClass::PropagationUnknown, Vec::new());
    let reason = route_not_ready_reason(&none, "repair route not ready", &missing, root);
    assert!(!reason.contains("calls this code"), "{reason}");
    let mut weak = weak_related_test();
    weak.relation_reason = crate::domain::RelationReason::SameModule;
    let same_module = gate_entry(SeamGripClass::PropagationUnknown, vec![weak]);
    let reason = route_not_ready_reason(&same_module, "repair route not ready", &missing, root);
    assert!(!reason.contains("calls this code"), "{reason}");
    let weakly = gate_entry(SeamGripClass::WeaklyGripped, vec![weak_related_test()]);
    let reason = route_not_ready_reason(&weakly, "repair route not ready", &missing, root);
    assert!(!reason.contains("calls this code"), "{reason}");
}

/// Activation-unknown seam that a test calls directly: the refusal names
/// that test and says its input may not reach the changed branch. A weaker
/// relation, or a seam with no related test, names nothing.
#[test]
fn activation_unknown_with_a_direct_call_names_the_calling_test() {
    use crate::analysis::seams::SeamGripClass;
    let root = RefusalRoot::named(Path::new("/repo"));
    let missing = vec!["incomplete evidence stage: activation".to_string()];

    let entry = gate_entry(SeamGripClass::ActivationUnknown, vec![weak_related_test()]);
    let reason = route_not_ready_reason(&entry, "repair route not ready", &missing, root);
    assert!(
        reason.contains("`at_threshold_runs` (tests/pricing.rs:12) calls this code")
            && reason.contains("its input reaches the changed branch"),
        "{reason}"
    );

    // A weaker relation listed before the direct caller never wins.
    let mut via_helper = weak_related_test();
    via_helper.test_name = "via_helper".to_string();
    via_helper.relation_reason = crate::domain::RelationReason::HelperOwnerCall;
    let both = gate_entry(
        SeamGripClass::ActivationUnknown,
        vec![via_helper, weak_related_test()],
    );
    let reason = route_not_ready_reason(&both, "repair route not ready", &missing, root);
    assert!(reason.contains("`at_threshold_runs`"), "{reason}");
    assert!(!reason.contains("`via_helper`"), "{reason}");

    // Negatives: a weaker relation and no related test.
    let mut weak = weak_related_test();
    weak.relation_reason = crate::domain::RelationReason::HelperOwnerCall;
    let helper = gate_entry(SeamGripClass::ActivationUnknown, vec![weak]);
    let reason = route_not_ready_reason(&helper, "repair route not ready", &missing, root);
    assert!(!reason.contains("calls this code"), "{reason}");
    let none = gate_entry(SeamGripClass::ActivationUnknown, Vec::new());
    let reason = route_not_ready_reason(&none, "repair route not ready", &missing, root);
    assert!(!reason.contains("calls this code"), "{reason}");
}

/// #11466: a return-value or error-path seam whose only blocker is the
/// missing test module names its stub route too (the stub adds the module);
/// a seam kind with no stub kind stays bare.
#[test]
fn module_only_blocker_names_the_return_and_error_stub_routes() -> Result<(), String> {
    use crate::analysis::new_test_target::{NewTestProposalBlocker, NewTestTargetAdmission};
    use crate::analysis::seams::{
        ExpectedSink, RepoSeam, RequiredDiscriminator, SeamGripClass, SeamKind,
    };
    let root = RefusalRoot::named(Path::new("/repo"));
    let build = |kind, required| {
        let mut entry = gate_entry(SeamGripClass::Ungripped, Vec::new());
        entry.seam = RepoSeam::new(
            "src/pricing.rs",
            "pricing::discounted_total",
            kind,
            42,
            88,
            "changed value",
            required,
            ExpectedSink::ReturnValue,
        );
        entry.evidence.new_test_target = Some(NewTestTargetAdmission {
            blocker: Some(NewTestProposalBlocker::NoTestModule),
            ..NewTestTargetAdmission::default()
        });
        entry
    };
    let only_target = |entry: &crate::analysis::ClassifiedSeam| -> Result<Vec<String>, String> {
        let blocked = entry
            .evidence
            .new_test_target
            .as_ref()
            .and_then(|admission| admission.missing_reason())
            .ok_or("the module blocker must name a missing reason")?;
        Ok(vec![
            crate::analysis::repair_route::SAFE_TEST_TARGET_EVIDENCE.to_string(),
            blocked,
        ])
    };

    let ret = build(
        SeamKind::ReturnValue,
        RequiredDiscriminator::ReturnValue {
            description: "changed value".to_string(),
        },
    );
    let missing = only_target(&ret)?;
    let reason = route_not_ready_reason(&ret, "repair route not ready", &missing, root);
    assert!(
        reason.contains("--at src/pricing.rs:88 --kind return_value")
            && reason.contains("no test module yet"),
        "{reason}"
    );

    let err = build(
        SeamKind::ErrorVariant,
        RequiredDiscriminator::ErrorVariant {
            variant: "Bad".to_string(),
        },
    );
    let missing = only_target(&err)?;
    let reason = route_not_ready_reason(&err, "repair route not ready", &missing, root);
    assert!(reason.contains("--kind error_path"), "{reason}");

    // Negatives: another missing fact keeps the bare label, and a seam
    // kind without a stub kind names no route.
    let mut more = only_target(&ret)?;
    more.push("incomplete evidence stage: propagation".to_string());
    let reason = route_not_ready_reason(&ret, "repair route not ready", &more, root);
    assert!(!reason.contains("ripr agent stub"), "{reason}");
    // Negative: no module blocker and nothing missing names no route.
    let mut plain = build(
        SeamKind::ReturnValue,
        RequiredDiscriminator::ReturnValue {
            description: "changed value".to_string(),
        },
    );
    plain.evidence.new_test_target = None;
    let reason = route_not_ready_reason(&plain, "repair route not ready", &[], root);
    assert!(!reason.contains("ripr agent stub"), "{reason}");
    let field = build(
        SeamKind::SideEffect,
        RequiredDiscriminator::Effect {
            sink: "log".to_string(),
        },
    );
    let missing = only_target(&field)?;
    let reason = route_not_ready_reason(&field, "repair route not ready", &missing, root);
    assert!(!reason.contains("--kind return_value"), "{reason}");
    assert!(!reason.contains("--kind error_path"), "{reason}");
    Ok(())
}

/// #12257 (`rust_slice_table_try_exit` shape): a test already calls the
/// owner directly, so an unknown activation stage is a lack of static
/// evidence, not a missing input. The refusal must say "unconfirmed", must
/// not claim an input is missing, and must still offer the stub route that
/// answers the missing boundary value. Eligibility stays fail-closed.
#[test]
fn unknown_activation_with_a_direct_call_is_worded_as_unconfirmed() -> Result<(), String> {
    use crate::analysis::seams::SeamGripClass;
    let config = crate::config::RiprConfig::default();
    let policy = AgentBriefPolicy::from_config(&config);
    let root = Path::new("/repo");
    let direct = crate::analysis::test_grip_evidence::RelatedTestGrip {
        assertion_targets_non_function: None,
        test_name: "it_works".to_string(),
        file: std::path::PathBuf::from("src/lib.rs"),
        line: 14,
        test_target: Some(
            crate::analysis::test_grip_evidence::TestTargetEvidence::fixture(
                "it_works",
                std::path::Path::new("src/lib.rs"),
                14,
            ),
        ),
        oracle_kind: crate::domain::OracleKind::RelationalCheck,
        oracle_strength: crate::domain::OracleStrength::Weak,
        evidence_summary: "relational assertion".to_string(),
        relation_reason: crate::domain::RelationReason::DirectOwnerCall,
        relation_confidence: crate::analysis::test_grip_evidence::RelationConfidence::High,
    };
    let mut entry = gate_entry(SeamGripClass::ReachableUnrevealed, vec![direct]);
    entry.evidence.activate = crate::domain::StageEvidence::new(
        crate::domain::StageState::Unknown,
        crate::domain::Confidence::Low,
        "test stage",
    );
    assert!(!repair_packet_eligibility(&entry).eligible());
    let refusal = repair_start_refusal_for_entry(root, &entry, policy)
        .ok_or("an unknown-activation seam must be refused")?;
    assert!(
        refusal
            .reason
            .contains("static confirmation that a test input reaches the changed code"),
        "{}",
        refusal.reason
    );
    assert!(
        !refusal
            .reason
            .contains("a test input that reaches the changed code")
            && refusal
                .reason
                .contains("--kind predicate` for a fill-in skeleton"),
        "{}",
        refusal.reason
    );
    Ok(())
}

/// #10622: a predicate boundary whose only missing evidence is the
/// boundary discriminator names the concrete manual route — the
/// predicate stub derives the boundary input from the changed
/// comparison — instead of leaving the reader at the jargon dead end.
/// A seam that also misses a safe test target keeps the bare label:
/// the stub alone would not ready that route.
#[test]
fn boundary_only_not_ready_names_the_stub_route() -> Result<(), String> {
    use crate::analysis::seams::SeamGripClass;
    let config = crate::config::RiprConfig::default();
    let policy = AgentBriefPolicy::from_config(&config);
    let root = Path::new("/repo");

    let targeted = crate::analysis::test_grip_evidence::RelatedTestGrip {
        assertion_targets_non_function: None,
        test_name: "it_works".to_string(),
        file: std::path::PathBuf::from("src/lib.rs"),
        line: 14,
        test_target: Some(
            crate::analysis::test_grip_evidence::TestTargetEvidence::fixture(
                "it_works",
                std::path::Path::new("src/lib.rs"),
                14,
            ),
        ),
        oracle_kind: crate::domain::OracleKind::RelationalCheck,
        oracle_strength: crate::domain::OracleStrength::Weak,
        evidence_summary: "relational assertion".to_string(),
        relation_reason: crate::domain::RelationReason::DirectOwnerCall,
        relation_confidence: crate::analysis::test_grip_evidence::RelationConfidence::High,
    };
    let mut boundary_only = gate_entry(SeamGripClass::WeaklyGripped, vec![targeted.clone()]);
    // Activation not observed: the boundary input is what is missing, so
    // the stub route applies (an observed boundary is #10683, below).
    boundary_only.evidence.activate = crate::domain::StageEvidence::new(
        crate::domain::StageState::Unknown,
        crate::domain::Confidence::Low,
        "test stage",
    );
    let refusal = repair_start_refusal_for_entry(root, &boundary_only, policy)
        .ok_or("a boundary-only not-ready seam must be refused")?;
    // `/repo` gains a drive on Windows and is console-quoted when it needs
    // it, so the expected root goes through the same binding the refusal
    // prints.
    let printed_root = shell_arg(&bound_root(&root.to_string_lossy()));
    assert!(
        refusal.reason.contains(&format!(
            "ripr agent stub --root {printed_root} --at src/pricing.rs:88 --kind predicate"
        )) && refusal
            .reason
            .contains("--kind predicate` for a fill-in skeleton, then rerun `ripr repair`"),
        "{}",
        refusal.reason
    );

    // Control: a seam that also misses a safe test target names no stub
    // route, because the skeleton alone would not ready that route.
    let also_missing_target = gate_entry(SeamGripClass::WeaklyGripped, vec![weak_related_test()]);
    let bare = repair_start_refusal_for_entry(root, &also_missing_target, policy)
        .ok_or("a target-missing not-ready seam must be refused")?;
    assert!(!bare.reason.contains("--kind predicate"), "{}", bare.reason);

    // #10683: activation observed and only a weak oracle on an admitted
    // direct test: reuse `check`'s wording, name that test, no stub route
    // and no internal jargon. Eligibility stays fail-closed.
    let mut observed = gate_entry(SeamGripClass::WeaklyGripped, vec![targeted.clone()]);
    // The discriminate stage grades the oracle weak (finding-side parity).
    observed.evidence.discriminate = crate::domain::StageEvidence::new(
        crate::domain::StageState::Weak,
        crate::domain::Confidence::High,
        "Only relational oracle found",
    );
    assert!(!repair_packet_eligibility(&observed).eligible());
    let refusal = repair_start_refusal_for_entry(root, &observed, policy)
        .ok_or("a weak-oracle boundary seam must be refused")?;
    assert_eq!(
        refusal.reason,
        format!(
            "repair route not ready: {} Related test: src/lib.rs:14 it_works",
            crate::domain::BOUNDARY_OBSERVED_WEAK_ORACLE_NEXT_STEP
        )
    );
    assert!(
        !refusal.reason.contains("producer-owned")
            && !refusal.reason.contains("agent stub")
            && !refusal.reason.contains("boundary test"),
        "{}",
        refusal.reason
    );

    // Discriminating negative: a credited strong oracle elsewhere is a
    // different gap, so the weak-oracle wording must not apply.
    let mut not_weak = observed.clone();
    not_weak.evidence.discriminate = crate::domain::StageEvidence::new(
        crate::domain::StageState::Unknown,
        crate::domain::Confidence::Low,
        "test stage",
    );
    assert!(super::weak_oracle_guidance(&observed).is_some());
    assert!(super::weak_oracle_guidance(&not_weak).is_none());
    // Several related tests: the boundary observer is ambiguous.
    let mut two = observed.clone();
    let mut other = targeted.clone();
    other.test_name = "other".to_string();
    two.evidence.related_tests.push(std::sync::Arc::new(other));
    assert!(super::weak_oracle_guidance(&two).is_none());

    let mut strong = targeted;
    strong.test_name = "pinned".to_string();
    strong.oracle_strength = crate::domain::OracleStrength::Strong;
    let mixed = gate_entry(
        SeamGripClass::WeaklyGripped,
        vec![weak_related_test(), strong],
    );
    assert!(super::weak_oracle_guidance(&mixed).is_none());
    Ok(())
}

/// A real (non-test-open) gate over a root with no usable workspace never
/// admits a seam it cannot find.
#[test]
fn the_real_gate_does_not_admit_a_seam_it_cannot_find() -> Result<(), String> {
    let gate = RepairStartGate::real(Path::new("/nonexistent-ripr-gate-root"));
    let refusal = gate
        .check("seam-1")
        .ok_or("an unfindable seam must not be admitted")?;
    assert_eq!(refusal.kind, RefusalKind::Unverified);
    let unnamed = gate
        .check_optional(None)
        .ok_or("a start naming no seam must not be admitted")?;
    let note = repair_start_withheld_note("/repo", "", &unnamed);
    assert!(
        note.contains("the recorded start") && !note.contains("seam ``"),
        "{note}"
    );
    Ok(())
}

/// #8728 follow-up: the displayed reason list bounds at three, but the
/// disclosed total counts distinct reasons across the whole inventory.
/// A fourth reason repeated by later seams must not inflate the total:
/// A, B, C, D, D has exactly one omitted distinct reason.
#[test]
fn no_eligible_reasons_total_dedups_repeated_omitted_reasons() {
    let (reasons, total) =
        collect_no_eligible_reasons(["a", "b", "c", "d", "d", "a", "e", "e", "e"].into_iter());
    assert_eq!(
        reasons,
        vec!["a".to_string(), "b".to_string(), "c".to_string()]
    );
    assert_eq!(total, 5, "five distinct reasons, not one per seam");
}

/// #17045: spots in files a scoped start never examined are named as such,
/// never as classified counts, and still offer the explicit-id route.
#[test]
fn outside_summary_names_unexamined_spots_without_a_classified_breakdown() {
    let only = OutsideCounts {
        unexamined: 12_999,
        ..OutsideCounts::default()
    };
    assert_eq!(
        only.summary().as_deref(),
        Some(
            "outside your changed lines, 12999 other spots in files your change does not touch were not examined; they are not listed, since that says nothing about your change (`ripr pilot` explores the whole repository)"
        )
    );
}

/// #15615: a changed spot is listed ahead of the outside counts, which
/// collapse into one summary row when the rows overflow the cap. The
/// fully changed-first control shows that ordering alone would push the
/// outside counts into the remainder instead.
#[test]
fn no_eligible_reasons_list_the_changed_spot_before_outside_counts() {
    let rows = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let outside_rows = rows(&[
        "2 repairable outside",
        "4 blocked outside",
        "3 noticed outside",
    ]);
    let outside = OutsideCounts {
        repairable: 2,
        blocked: 4,
        noticed: 3,
        unexamined: 0,
    };
    let (listed, total) =
        order_no_eligible_reasons(&[], &rows(&["changed at :12"]), &outside_rows, outside);
    assert_eq!(listed.len(), 2, "{listed:?}");
    assert_eq!(listed[0], "changed at :12");
    assert_eq!(
        listed[1],
        "outside your changed lines, 2 repairable spots are not offered, 4 cannot start a repair and 3 are already noticed by existing tests; they are not listed, since that says nothing about your change (to repair an outside spot anyway, pass its id: `ripr repair <seam-id>`)"
    );
    assert_eq!(total, 2, "nothing is hidden behind a remainder");

    // Changed detail past the cap: two changed rows and the summary are
    // listed, and the third changed row is the remainder.
    let (listed, total) = order_no_eligible_reasons(
        &[],
        &rows(&["changed at :11", "changed at :19", "changed at :27"]),
        &outside_rows,
        outside,
    );
    assert_eq!(listed[..2], rows(&["changed at :11", "changed at :19"]));
    assert!(
        listed[2].starts_with("outside your changed lines, "),
        "{listed:?}"
    );
    assert_eq!(total, 4);

    // Rows that fit keep their own wording, changed first.
    let (listed, total) = order_no_eligible_reasons(
        &[],
        &rows(&["changed at :12"]),
        &rows(&["3 noticed outside"]),
        OutsideCounts {
            noticed: 3,
            ..OutsideCounts::default()
        },
    );
    assert_eq!(listed, rows(&["changed at :12", "3 noticed outside"]));
    assert_eq!(total, 2);

    // Without a changed row the outside rows keep the plain cap.
    let (listed, total) = order_no_eligible_reasons(&[], &[], &outside_rows, outside);
    assert_eq!(listed, outside_rows);
    assert_eq!(total, 3);
}

fn awaiting(
    id_tail: char,
    seam: &str,
    head: &str,
    created: u64,
) -> Result<RepairAttemptManifest, String> {
    Ok(RepairAttemptManifest {
        schema_version: crate::app::repair_attempt::REPAIR_ATTEMPT_SCHEMA_VERSION.to_string(),
        kind: "repair_attempt".to_string(),
        repair_attempt_id: RepairAttemptId::parse(format!(
            "repair-attempt-{}",
            id_tail.to_string().repeat(24)
        ))?,
        state: RepairAttemptState::AwaitingEdit,
        root: ".".to_string(),
        store: None,
        repository_head: head.to_string(),
        producer_version: "test".to_string(),
        seam_id: seam.to_string(),
        gap_binding: None,
        created_unix_ms: created,
        artifacts: Vec::new(),
        next_command: format!("ripr agent repair --root . --attempt {id_tail} --phase after"),
        limitations: Vec::new(),
        non_claims: Vec::new(),
        after: None,
        focused_receipt_evaluation: None,
        last_after_refusal: None,
        after_refusal_count: 0,
        after_refusal_history: Vec::new(),
        terminal_artifacts: Vec::new(),
    })
}

fn tally_of(attempts: &[(char, RepairAttemptState, u64, bool)]) -> Result<ContinueTally, String> {
    let mut tally = ContinueTally::default();
    for (tail, state, created, bound) in attempts {
        let mut manifest = awaiting(*tail, "seam1", "head1", *created)?;
        manifest.state = state.clone();
        if *bound {
            manifest
                .artifacts
                .push(crate::app::repair_attempt::RepairAttemptArtifact {
                    role: crate::app::python_repair_binding::BINDING_ARTIFACT_ROLE.to_string(),
                    path: "binding.json".to_string(),
                    sha256: "0".repeat(64),
                    bytes: 2,
                });
        }
        tally.add(&manifest);
    }
    Ok(tally)
}

/// #11597: the implicit already-complete route is open only when the
/// newest creation time is unique and finished, with no prepared,
/// trust-bound or eligible attempt anywhere in the store.
#[test]
fn implicit_already_complete_is_fail_closed_on_every_other_attempt() -> Result<(), String> {
    use RepairAttemptState::{AwaitingEdit, Failed, Prepared, ReadyToFinish};
    let id = |tail: char| format!("repair-attempt-{}", tail.to_string().repeat(24));
    // Positive: a lone newest finished attempt, older terminal ones ignored.
    let open = tally_of(&[('a', Failed, 1, false), ('b', ReadyToFinish, 2, false)])?;
    assert_eq!(
        open.already_complete_candidate()
            .map(|id| id.as_str().to_string()),
        Some(id('b'))
    );
    // Tied newest creation times: no attempt is the newest.
    let tied = tally_of(&[
        ('a', ReadyToFinish, 5, false),
        ('b', ReadyToFinish, 5, false),
    ])?;
    assert!(tied.already_complete_candidate().is_none());
    // A newer prepared attempt is the newest and not finished.
    let newer_prepared = tally_of(&[('a', ReadyToFinish, 1, false), ('b', Prepared, 2, false)])?;
    assert!(newer_prepared.already_complete_candidate().is_none());
    // An older prepared attempt still blocks the report.
    let older_prepared = tally_of(&[('a', Prepared, 1, false), ('b', ReadyToFinish, 2, false)])?;
    assert!(older_prepared.already_complete_candidate().is_none());
    // An older trust-bound attempt blocks it too.
    let older_bound = tally_of(&[('a', AwaitingEdit, 1, true), ('b', ReadyToFinish, 2, false)])?;
    assert_eq!(older_bound.trust_bound, 1);
    assert!(older_bound.already_complete_candidate().is_none());
    // An older eligible awaiting attempt means continue proceeds instead.
    let older_eligible = tally_of(&[
        ('a', AwaitingEdit, 1, false),
        ('b', ReadyToFinish, 2, false),
    ])?;
    assert!(older_eligible.already_complete_candidate().is_none());
    Ok(())
}

#[test]
fn reuse_picks_the_newest_awaiting_attempt_for_the_same_seam_and_head() -> Result<(), String> {
    let older = awaiting('a', "seam1", "head1", 10)?;
    let newer = awaiting('b', "seam1", "head1", 20)?;
    let picked = pick_reusable_attempt([&older, &newer].into_iter(), "seam1", "head1");
    assert_eq!(
        picked.map(|attempt| attempt.attempt_id),
        Some(newer.repair_attempt_id.as_str().to_string())
    );
    Ok(())
}

#[test]
fn reuse_ignores_other_seams_other_heads_and_non_awaiting_states() -> Result<(), String> {
    let other_seam = awaiting('a', "seam2", "head1", 10)?;
    let other_head = awaiting('b', "seam1", "head0", 10)?;
    let mut finished = awaiting('c', "seam1", "head1", 10)?;
    finished.state = RepairAttemptState::ReadyToFinish;
    let mut failed = awaiting('d', "seam1", "head1", 10)?;
    failed.state = RepairAttemptState::Failed;
    assert!(
        pick_reusable_attempt(
            [&other_seam, &other_head, &finished, &failed].into_iter(),
            "seam1",
            "head1"
        )
        .is_none()
    );
    Ok(())
}

/// #8726: an attempt that spent its after-phase retry budget refuses its
/// after phase, so a repeated repair must start a fresh attempt instead of
/// resuming it. An older attempt still within budget remains reusable.
#[test]
fn reuse_skips_an_attempt_that_spent_its_retry_budget() -> Result<(), String> {
    let mut spent = awaiting('a', "seam1", "head1", 20)?;
    spent.after_refusal_count = crate::app::repair_attempt::REPAIR_ATTEMPT_AFTER_REFUSAL_BUDGET;
    assert!(pick_reusable_attempt([&spent].into_iter(), "seam1", "head1").is_none());
    let within = awaiting('b', "seam1", "head1", 10)?;
    let picked = pick_reusable_attempt([&spent, &within].into_iter(), "seam1", "head1");
    assert_eq!(
        picked.map(|attempt| attempt.attempt_id),
        Some(within.repair_attempt_id.as_str().to_string())
    );
    Ok(())
}

/// RIPR-SPEC-0026: routing is adapter identity, while user-facing repair
/// ownership keeps JavaScript's output label for the TypeScript family's JS
/// suffixes. This is the owner the terminal no-seam route and gap-bound
/// record dispatch both read.
#[test]
fn non_rust_language_preserves_javascript_output_label() {
    assert_eq!(
        non_rust_language(std::path::Path::new("src/pricing.js")),
        Some("JavaScript")
    );
    assert_eq!(
        non_rust_language(std::path::Path::new("src/pricing.mjs")),
        Some("JavaScript")
    );
    assert_eq!(
        non_rust_language(std::path::Path::new("src/pricing.ts")),
        Some("TypeScript")
    );
    assert_eq!(non_rust_language(std::path::Path::new("src/lib.rs")), None);
}

/// RIPR-SPEC-0310: TypeScript-family languages have a gap-bound verify
/// route; Python keeps the plain manual route of #9102.
#[test]
fn terminal_reason_names_gap_bound_verify_only_for_typescript_family_languages() {
    let typescript = no_seam_inventory_reason("TypeScript", "src/pricing.ts");
    assert!(
        typescript.contains("--format check-findings-json"),
        "{typescript}"
    );
    assert!(typescript.contains("--gap-id"), "{typescript}");
    let javascript = no_seam_inventory_reason("JavaScript", "src/pricing.js");
    assert!(
        javascript.contains("--format check-findings-json"),
        "{javascript}"
    );
    assert!(javascript.contains("--gap-id"), "{javascript}");
    // #18825: the route states each rule `agent verify` enforces on it, so
    // following it cannot dead-end on a rule it never named.
    for route in [&typescript, &javascript] {
        for rule in [
            "to a file inside this root",
            "refuses a path outside the root",
            "--gap-id <the finding's canonical_gap_id in the saved file>",
            "records an incomplete analysis (its `analysis_outcome.analysis_complete` is not true)",
            "ends at the hand-written test and the project's own test run",
        ] {
            assert!(route.contains(rule), "route lost {rule:?}: {route}");
        }
        // The check screen prints no `Gap ID` line for these findings, so the
        // route must not send the reader there for the id.
        assert!(!route.contains("printed by check"), "{route}");
    }
    let python = no_seam_inventory_reason("Python", "pricing/core.py");
    assert!(!python.contains("check-findings-json"), "{python}");
    assert!(!python.contains("analysis_complete"), "{python}");
    assert!(
        python.contains("If it names a missing discriminator"),
        "{python}"
    );
    assert!(
        python.contains("If it prints a verify command, run it."),
        "{python}"
    );
}

/// #11619: the check screen's plain terminal reason keeps the same route
/// and verify pointers as the shared reason and only swaps jargon, so the
/// repair, agent and JSON surfaces stay on the shared wording.
#[test]
fn plain_terminal_reason_swaps_only_jargon() {
    for (language, file) in [
        ("TypeScript", "src/pricing.ts"),
        ("JavaScript", "src/pricing.js"),
    ] {
        let shared = no_seam_inventory_reason(language, file);
        let plain = no_seam_inventory_reason_plain(language, file);
        assert!(shared.contains("seam inventory") && shared.contains("discriminator"));
        assert!(
            !plain.contains("seam") && !plain.contains("discriminator"),
            "{plain}"
        );
        assert_eq!(
            plain,
            shared
                .replace("seam inventory", "spot list")
                .replace("no seam to start", "no spot to start")
                .replace("missing discriminator", "missing check"),
            "plain wording drifted from the shared route"
        );
    }
}

/// #9102: a canonical gap id or preview finding id of a routed non-Rust
/// language is a terminal state of the delegated loop, named by the
/// typed language wire string.
#[test]
fn non_rust_item_language_names_gap_and_preview_probe_ids() {
    let cases = [
        (
            "gap:python:pricing/core.py:bulk_discount_rate:predicate_boundary:predicate:units>=20",
            Some("Python"),
        ),
        (
            "probe:pricing_core.py:python_preview:6705c5d5",
            Some("Python"),
        ),
        (
            "repo-probe:src_discount.ts:typescript_preview:2396aec1",
            Some("TypeScript"),
        ),
        (
            "gap:typescript:typescript_preview:2396aec1",
            Some("TypeScript"),
        ),
        // Discriminating negatives: Rust ids, stale-looking ids, an
        // unknown language wire and malformed shapes stay un-named so
        // they keep the generic stale-id guidance.
        ("gap:rust:src/lib.rs:add:call_deletion:x", None),
        ("probe:src_lib.rs:12:predicate", None),
        ("probe:src_lib.rs:rust_preview:abcd1234", None),
        ("gap:cobol:legacy.cbl:run:x", None),
        ("probe:a_py:python_preview", None),
        ("probe:a.py:python_preview:abcd:extra", None),
        ("python_preview", None),
        ("seam-discount-boundary-equality", None),
    ];
    for (item, expected) in cases {
        assert_eq!(non_rust_item_language(item), expected, "item `{item}`");
    }
}

/// #9102: the unknown-item message for a non-Rust gap names the
/// terminal reason and the manual route; a Rust-shaped stale id keeps
/// the stale-id guidance and never claims the terminal reason.
#[test]
fn unknown_repair_item_names_terminal_reason_only_for_non_rust_items() {
    let root = Path::new("repo");
    let python = unknown_repair_item(root, "probe:pricing_core.py:python_preview:6705c5d5");
    assert!(
        python.contains("covers Rust files only")
            && python.contains("Python")
            && python.contains("not a stale id"),
        "{python}"
    );
    let rust = unknown_repair_item(root, "probe:src_lib.rs:12:predicate");
    assert!(
        rust.contains("stale or maps to no current gap")
            && !rust.contains("covers Rust files only"),
        "{rust}"
    );
}

/// #13791: only a scope whose routed changed files are all enabled
/// TypeScript/Python preview files reads as preview-only; any Rust or
/// other-language file, or a disabled adapter, keeps the generic
/// wording.
#[test]
fn preview_only_scope_languages_requires_every_routed_file_to_be_enabled_preview() {
    use crate::domain::LanguageId::{Python, Rust, TypeScript};
    use std::path::PathBuf;
    let files = |paths: &[&str]| paths.iter().map(PathBuf::from).collect::<Vec<_>>();
    let all = [Rust, TypeScript, Python];
    assert_eq!(
        preview_only_scope_languages(&files(&["src/a.ts", "README.md", "t/a.test.ts"]), &all),
        vec!["TypeScript"]
    );
    assert_eq!(
        preview_only_scope_languages(&files(&["b.py", "a.ts"]), &all),
        vec!["Python", "TypeScript"]
    );
    assert_eq!(
        preview_only_scope_languages(&files(&["web/app.js", "web/a.mjs"]), &all),
        vec!["JavaScript"]
    );
    assert_eq!(
        preview_only_scope_languages(&files(&["web/app.js", "src/a.ts"]), &all),
        vec!["JavaScript", "TypeScript"]
    );
    for (scope, enabled) in [
        (files(&["src/a.ts", "src/lib.rs"]), &all[..]),
        (files(&["src/lib.rs"]), &all[..]),
        (files(&["lib/Pricing.pm", "a.py"]), &all[..]),
        (files(&["src/a.ts"]), &[Rust][..]),
        (files(&["README.md"]), &all[..]),
        (Vec::new(), &all[..]),
    ] {
        assert!(
            preview_only_scope_languages(&scope, enabled).is_empty(),
            "{scope:?} under {enabled:?} must not read as preview-only"
        );
    }
}

/// #13571: only a scope whose routed files are all Python, with Python
/// not enabled, reads as disabled-Python; enabled Python, any other
/// routed language, or no routed file stays empty.
#[test]
fn disabled_python_scope_languages_requires_all_routed_python_and_disabled() {
    use crate::domain::LanguageId::{Python, Rust, TypeScript};
    use std::path::PathBuf;
    let files = |paths: &[&str]| paths.iter().map(PathBuf::from).collect::<Vec<_>>();
    assert_eq!(
        disabled_python_scope_languages(
            &files(&["lib/pricing.py", "README.md", "t/test_pricing.py"]),
            &[Rust]
        ),
        vec!["Python"]
    );
    for (scope, enabled) in [
        (files(&["lib/pricing.py"]), &[Rust, Python][..]),
        (files(&["lib/pricing.py", "src/lib.rs"]), &[Rust][..]),
        (files(&["lib/pricing.py", "src/a.ts"]), &[Rust][..]),
        (files(&["lib/pricing.py", "lib/Pricing.pm"]), &[Rust][..]),
        (files(&["web/app.js"]), &[Rust][..]),
        (files(&["README.md"]), &[Rust][..]),
        (Vec::new(), &[Rust][..]),
        (files(&["src/a.ts"]), &[Rust, TypeScript][..]),
    ] {
        assert!(
            disabled_python_scope_languages(&scope, enabled).is_empty(),
            "{scope:?} under {enabled:?} must not read as disabled-Python"
        );
    }
}

/// TypeScript-family and Python items carry the conditional gap-bound start;
/// unsupported non-Rust languages do not.
#[test]
fn gap_bound_start_pointer_includes_javascript_and_excludes_perl() {
    for language in ["TypeScript", "JavaScript", "Python"] {
        assert!(
            gap_bound_start_pointer(language).contains("--gap-id"),
            "{language}"
        );
    }
    assert!(gap_bound_start_pointer("Perl").is_empty());
}

/// #13791: the route names `check --format agent` first (the remedy a
/// refusal envelope derives) and the gap-bound start only conditionally.
#[test]
fn preview_seam_route_names_check_agent_first_and_the_start_conditionally() {
    let route = preview_seam_route(
        Path::new("repo"),
        PreviewCheckInput::Base("main"),
        &["TypeScript"],
    );
    assert!(
        route.starts_with("run `ripr check --root ")
            && route.contains(" --base main --format agent` for its findings")
            && route.contains("when that prints a `ripr agent repair --gap-id <gap> --base main --phase before` start")
            && route.contains("no seam exists for TypeScript preview code")
            && route.contains("covers Rust files only")
            && !route.contains("current config")
            && !route.contains('\n'),
        "{route}"
    );
    let unbased = preview_seam_route(Path::new("repo"), PreviewCheckInput::Default, &["Python"]);
    assert!(
        unbased.starts_with("run `ripr check --root ")
            && unbased.contains("repo --format agent` for its findings")
            && unbased.contains("--base <base> --phase before"),
        "{unbased}"
    );
}

/// #13791 review: a saved-patch brief's route replays that patch with
/// `--diff <absolute path>` (never `--base`), and a `--files` brief's
/// route says the current diff need not match the selection.
#[test]
fn preview_seam_route_replays_a_saved_patch_and_qualifies_a_files_scope() {
    let diff = Path::new("/work/repo dir/change.diff");
    let route = preview_seam_route(
        Path::new("repo"),
        PreviewCheckInput::Diff(diff),
        &["TypeScript"],
    );
    let expected = preview_check_command(Path::new("repo"), PreviewCheckInput::Diff(diff));
    assert!(
        route.starts_with(&format!("run `{expected}` for its findings"))
            && expected.ends_with(&format!(
                " --diff {} --format agent",
                shell_arg(&bound_root("/work/repo dir/change.diff"))
            ))
            && (cfg!(windows) || expected.contains(" --diff '/work/repo dir/change.diff' "))
            && !expected.contains("--base")
            && route.contains("--base <base> --phase before")
            && !route.contains('\n'),
        "{route}"
    );
    let files = preview_seam_route(
        Path::new("repo"),
        PreviewCheckInput::CurrentDiffNotFiles,
        &["Python"],
    );
    assert!(
        files.contains("repo --format agent` for the current diff's findings (that diff need not match the --files selection)")
            && !files.contains("--diff")
            && !files.contains(" --base main"),
        "{files}"
    );
    assert_eq!(
        preview_check_command(Path::new("repo"), PreviewCheckInput::Base("main")),
        preview_check_command(Path::new("repo"), PreviewCheckInput::Default)
            .replace(" --format agent", " --base main --format agent")
    );
    assert_eq!(
        preview_item_language("probe:src_a.ts:typescript_preview:abcd1234"),
        Some("TypeScript")
    );
    assert_eq!(preview_item_language("gap:python:a.py:f:x"), Some("Python"));
    assert_eq!(preview_item_language("probe:src_lib.rs:12:predicate"), None);
    assert_eq!(preview_item_language("seam-discount"), None);
}

#[test]
fn reuse_refuses_a_python_trust_bound_attempt() -> Result<(), String> {
    let mut bound = awaiting('a', "seam1", "head1", 10)?;
    bound
        .artifacts
        .push(crate::app::repair_attempt::RepairAttemptArtifact {
            role: crate::app::python_repair_binding::BINDING_ARTIFACT_ROLE.to_string(),
            path: "binding.json".to_string(),
            sha256: "0".repeat(64),
            bytes: 1,
        });
    assert!(pick_reusable_attempt([&bound].into_iter(), "seam1", "head1").is_none());
    Ok(())
}

/// Owns a temp test root so a mid-test failure cleans up instead of
/// leaking the directory; mirrors the facade `Fixture` guard.
struct TempRootGuard {
    root: std::path::PathBuf,
}

impl Drop for TempRootGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn facts<'a>(
    eligible_ids: &'a [String],
    total_seams: usize,
    reasons: &'a [String],
    reasons_total: usize,
    start_spec: Option<&'a CommandSpec>,
) -> RepairStartFacts<'a> {
    RepairStartFacts {
        root_display: ".",
        eligible_ids,
        total_seams,
        ineligible_reasons: reasons,
        ineligible_reasons_total: reasons_total,
        head: Some("head1"),
        candidate_notes: &[],
        start_spec,
        change: NoEligibleChange::Other,
    }
}

#[test]
fn decide_zero_visible_seams_yields_setup_outcome() -> Result<(), String> {
    match decide_repair_start(&facts(&[], 0, &[], 0, None))? {
        RepairStartDecision::NoEligible {
            total_seams,
            reasons,
            reasons_total,
            ..
        } => {
            if total_seams != 0 || !reasons.is_empty() || reasons_total != 0 {
                return Err("setup outcome must carry zero seams".to_string());
            }
            Ok(())
        }
        RepairStartDecision::Start { .. } | RepairStartDecision::Action(..) => {
            Err("zero visible seams must not start or select".to_string())
        }
    }
}

#[test]
fn decide_zero_eligible_seams_yields_limitation_outcome() -> Result<(), String> {
    let reasons = vec!["repair route not ready".to_string()];
    match decide_repair_start(&facts(&[], 2, &reasons, 1, None))? {
        RepairStartDecision::NoEligible {
            total_seams,
            reasons,
            reasons_total,
            ..
        } => {
            if total_seams != 2
                || reasons != ["repair route not ready".to_string()]
                || reasons_total != 1
            {
                return Err("limitation outcome must carry the evidence".to_string());
            }
            Ok(())
        }
        RepairStartDecision::Start { .. } | RepairStartDecision::Action(..) => {
            Err("zero eligible seams must not start or select".to_string())
        }
    }
}

/// #8728: the bounded reason list and its total travel together, so a
/// truncated list can disclose its remainder instead of reading as
/// complete.
#[test]
fn decide_zero_eligible_carries_reason_total_for_disclosure() -> Result<(), String> {
    let reasons = vec![
        "repair route not ready".to_string(),
        "cross-language oracle visibility unresolved".to_string(),
        "repair target unresolved".to_string(),
    ];
    match decide_repair_start(&facts(&[], 5, &reasons, 5, None))? {
        RepairStartDecision::NoEligible {
            reasons,
            reasons_total,
            ..
        } => {
            if reasons.len() != 3 || reasons_total != 5 {
                return Err(format!(
                    "bounded list must stay at three with the total beside it: {reasons:?} of {reasons_total}"
                ));
            }
            Ok(())
        }
        RepairStartDecision::Start { .. } | RepairStartDecision::Action(..) => {
            Err("zero eligible seams must not start or select".to_string())
        }
    }
}

/// A single candidate without an offered command is not executable:
/// the decision degrades to inspect, never to a start.
#[test]
fn decide_single_candidate_without_spec_does_not_start() -> Result<(), String> {
    let eligible = vec!["seam:demo".to_string()];
    match decide_repair_start(&facts(&eligible, 1, &[], 0, None))? {
        RepairStartDecision::Action(action, _) => {
            if action.is_executable() {
                return Err("an unoffered candidate must not execute".to_string());
            }
            Ok(())
        }
        RepairStartDecision::Start { .. } => {
            Err("an unoffered candidate must not start".to_string())
        }
        RepairStartDecision::NoEligible { .. } => {
            Err("one eligible seam is not a zero outcome".to_string())
        }
    }
}

/// Several eligible seams never start: the shared selector binds a
/// bounded choice, and the offered command is ignored for a list.
#[test]
fn decide_several_candidates_select_instead_of_starting() -> Result<(), String> {
    let eligible = vec!["seam:a".to_string(), "seam:b".to_string()];
    let spec = repair_start_command_spec(".", "seam:a");
    match decide_repair_start(&facts(&eligible, 2, &[], 0, Some(&spec)))? {
        RepairStartDecision::Action(action, _) => {
            if action.action_class() != NextActionClass::ChooseItem {
                return Err("several candidates must choose, not run".to_string());
            }
            if action.is_executable() {
                return Err("a candidate list must not be executable".to_string());
            }
            Ok(())
        }
        RepairStartDecision::Start { .. } => {
            Err("several eligible seams must not start implicitly".to_string())
        }
        RepairStartDecision::NoEligible { .. } => {
            Err("eligible seams are not a zero outcome".to_string())
        }
    }
}

/// One candidate with its offered command and a readable HEAD starts
/// exactly that seam; an unreadable HEAD must not start.
#[test]
fn decide_single_candidate_starts_only_with_spec_and_head() -> Result<(), String> {
    let eligible = vec!["seam:demo".to_string()];
    let spec = repair_start_command_spec(".", "seam:demo");
    match decide_repair_start(&facts(&eligible, 1, &[], 0, Some(&spec)))? {
        RepairStartDecision::Start { seam_id } if seam_id == "seam:demo" => {}
        _ => return Err("one offered candidate at a fresh HEAD must start".to_string()),
    }
    let mut headless = facts(&eligible, 1, &[], 0, Some(&spec));
    headless.head = None;
    if matches!(
        decide_repair_start(&headless)?,
        RepairStartDecision::Start { .. }
    ) {
        return Err("an unreadable HEAD must not start a repair".to_string());
    }
    Ok(())
}

/// Every ineligibility reason keeps its own distinct, human label.
#[test]
fn ineligibility_labels_are_distinct_and_exact() -> Result<(), String> {
    // #9604: labels render verbatim in user-facing refusal lists, so they
    // must read as sentences, not internal-enum spellings.
    let labels = [
        (
            RepairPacketIneligibility::ClassNotHeadlineEligible,
            "ripr does not start an automatic repair for this kind of finding",
        ),
        (
            RepairPacketIneligibility::CrossLanguageOracleVisibilityUnresolved,
            "ripr cannot resolve which external-language observer would notice this gap",
        ),
        (
            RepairPacketIneligibility::CrossLanguageTestTargetUnresolved,
            "ripr cannot resolve a safe external-language test target for this gap",
        ),
        (
            RepairPacketIneligibility::RouteNotReady,
            "repair route not ready",
        ),
    ];
    for (reason, expected) in labels {
        if ineligibility_label(reason) != expected {
            return Err(format!("{reason:?} must read {expected:?}"));
        }
    }
    Ok(())
}

/// An ambiguous item lists at most eight seams, sorted, and counts the
/// rest; the retry names the explicit seam form, never a pick.
#[test]
fn ambiguous_gap_item_sorts_and_bounds_the_listing() -> Result<(), String> {
    let root = Path::new("/ripr-task-first-root");
    let few = ambiguous_gap_item(root, "gap:x", &["seam:b", "seam:a"]);
    if !few.contains("names 2 gaps; select one explicitly: seam:a, seam:b.")
        || few.contains("more)")
    {
        return Err(format!(
            "two matches must list sorted without a tail:\n{few}"
        ));
    }
    let ids: Vec<String> = (0..10).map(|n| format!("seam:{n}")).collect();
    let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
    let many = ambiguous_gap_item(root, "gap:x", &refs);
    for expected in [
        "names 10 gaps",
        "seam:0, seam:1, seam:2, seam:3, seam:4, seam:5, seam:6, seam:7 (and 2 more).",
        "ripr repair <seam-id> --root",
    ] {
        if !many.contains(expected) {
            return Err(format!("bounded listing must carry {expected:?}:\n{many}"));
        }
    }
    if many.contains("seam:8") || many.contains("seam:9") {
        return Err(format!("listing must stop at eight seams:\n{many}"));
    }
    Ok(())
}

/// #11466: each ambiguous candidate carries its seam ID first (what the
/// retry takes), then kind, normalized expression and owner; a long
/// expression is cut so one line stays readable.
#[test]
fn ambiguous_candidates_describe_what_tells_them_apart() {
    use crate::analysis::seams::SeamGripClass;
    let entry = gate_entry(SeamGripClass::Ungripped, Vec::new());
    let text = describe_ambiguous_seam(&entry);
    assert!(
        text.starts_with(entry.seam.id().as_str())
            && text.contains("`amount >= discount_threshold`")
            && text.contains("in pricing::discounted_total"),
        "{text}"
    );
    // #18062: the line tells apart candidates whose kind, expression and
    // owner are identical (two `None =>` arms in one function).
    assert!(
        text.ends_with(&format!(", line {})", entry.seam.display_line())),
        "{text}"
    );
    let mut long = gate_entry(SeamGripClass::Ungripped, Vec::new());
    long.seam = crate::analysis::seams::RepoSeam::new(
        "src/pricing.rs",
        "pricing::discounted_total",
        crate::analysis::seams::SeamKind::PredicateBoundary,
        42,
        88,
        format!("a\n   {}", "b".repeat(80)),
        crate::analysis::seams::RequiredDiscriminator::BoundaryValue {
            description: "x".to_string(),
        },
        crate::analysis::seams::ExpectedSink::ReturnValue,
    );
    let text = describe_ambiguous_seam(&long);
    assert!(text.contains("`a bbbb") && text.contains("...`"), "{text}");
    assert!(!text.contains('\n'), "{text}");
}

/// The bound keeps the first eight matches in the order the caller supplied
/// (analysis order), then sorts only that window for display: it is not the
/// eight lowest IDs overall.
#[test]
fn ambiguous_gap_item_bounds_before_sorting() -> Result<(), String> {
    let root = Path::new("/ripr-task-first-root");
    let ids: Vec<String> = (0..10).rev().map(|n| format!("seam:{n}")).collect();
    let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
    let many = ambiguous_gap_item(root, "gap:x", &refs);
    let expected = "seam:2, seam:3, seam:4, seam:5, seam:6, seam:7, seam:8, seam:9 (and 2 more).";
    if !many.contains(expected) {
        return Err(format!(
            "the first eight supplied matches must list sorted:\n{many}"
        ));
    }
    if many.contains("seam:0") || many.contains("seam:1,") {
        return Err(format!(
            "the two omitted matches must not be listed:\n{many}"
        ));
    }
    Ok(())
}

/// A stale check-printed finding ID is named as stale; any other
/// unknown item gets the plain no-seam message. Both route to pilot.
#[test]
fn unknown_repair_item_distinguishes_stale_finding_ids() -> Result<(), String> {
    let root = Path::new("/ripr-task-first-root");
    for item in ["probe:abc", "repo-probe:abc"] {
        let message = unknown_repair_item(root, item);
        if !message.contains("finding ID is stale or maps to no current gap")
            || !message.contains("ripr pilot --root")
        {
            return Err(format!("{item} must be named stale:\n{message}"));
        }
    }
    let plain = unknown_repair_item(root, "seam:ghost");
    if plain.contains("stale")
        || !plain.contains("repair item `seam:ghost` names no gap in the selected root")
        || !plain.contains("ripr pilot --root")
    {
        return Err(format!("plain unknown item message drifted:\n{plain}"));
    }
    Ok(())
}

/// An ineligible subject names item, seam and reason, states that no
/// attempt started, and points at the seam listing.
#[test]
fn ineligible_repair_item_names_reason_and_no_attempt() -> Result<(), String> {
    let message = ineligible_repair_item(
        Path::new("/ripr-task-first-root"),
        "gap:x",
        "seam:y",
        "configured off",
    );
    for expected in [
        "repair item `gap:x` names gap `seam:y`",
        "not ready for an automatic repair: configured off",
        "no repair attempt was started",
        "ripr pilot --root",
    ] {
        if !message.contains(expected) {
            return Err(format!("refusal must carry {expected:?}:\n{message}"));
        }
    }
    Ok(())
}

/// An explicit attempt ID that is not a valid ID refuses before any
/// store read, naming the flag; it never falls through to selection.
#[test]
fn explicit_invalid_attempt_id_is_refused_by_flag() -> Result<(), String> {
    let root = Path::new("/ripr-task-first-root-missing");
    match select_continue_attempt(root, Some("../escape")) {
        Err(error) if error.starts_with("continue --attempt: ") => Ok(()),
        Err(error) => Err(format!("refusal must name the flag, got: {error}")),
        Ok(_) => Err("a path-shaped attempt ID must be refused".to_string()),
    }
}

/// A card failure after publication names the started attempt and its
/// recovery: the message must never imply no attempt exists.
#[test]
fn card_after_publish_message_names_the_started_attempt() -> Result<(), String> {
    let message = card_after_publish_message("attempt-1", "seam:demo", "ROOT", "card refused");
    for expected in [
        "repair started attempt `attempt-1`",
        "gap `seam:demo`",
        "card refused",
        "ripr status --attempt attempt-1 --root ROOT",
        "ripr continue --attempt attempt-1 --root ROOT",
    ] {
        if !message.contains(expected) {
            return Err(format!("message must carry {expected:?}:\n{message}"));
        }
    }
    for forbidden in ["failed to start", "no attempt"] {
        if message.contains(forbidden) {
            return Err(format!(
                "message must not imply no attempt exists:\n{message}"
            ));
        }
    }
    Ok(())
}

/// #10698: the files check names for the commit step are exactly the
/// tracked production files that differ from HEAD, so the printed start
/// is never one the before phase refuses for a dirty tree.
#[test]
fn dirty_paths_outside_surface_mirror_the_start_premise_check() -> Result<(), String> {
    use crate::testing::fixture_git::fixture_git_ok as run_git;

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| format!("test clock failed: {error}"))?
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ripr-task-first-dirty-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(root.join("tests"))
        .and_then(|()| std::fs::create_dir_all(root.join("src")))
        .map_err(|error| format!("create {} failed: {error}", root.display()))?;
    let root = root
        .canonicalize()
        .map_err(|error| format!("canonicalize {} failed: {error}", root.display()))?;
    let _guard = TempRootGuard { root: root.clone() };
    run_git(&root, &["init"])?;
    run_git(
        &root,
        &["config", "user.email", "ripr-test@example.invalid"],
    )?;
    run_git(&root, &["config", "user.name", "RIPR Test"])?;
    for (file, text) in [
        ("pricing.py", "x = 1\n"),
        ("tests/test_pricing.py", "y = 1\n"),
        ("tests/conftest.py", "z = 1\n"),
        ("util.py", "u = 1\n"),
        ("src/[ab].py", "g = 1\n"),
    ] {
        std::fs::write(root.join(file), text)
            .map_err(|error| format!("write {file} failed: {error}"))?;
    }
    run_git(&root, &["add", "."])?;
    run_git(&root, &["commit", "--no-gpg-sign", "-m", "initial"])?;

    let packet = serde_json::json!({
        "packets": [{
            "seam_id": "gap-1",
            "allowed_edit_surface": ["tests/test_pricing.py"],
            "forbidden_files": ["pricing.py"],
            "recommended_test": {"file": "tests/test_pricing.py", "name": "tests/test_pricing.py::t"}
        }]
    });
    let policy =
        crate::app::repair_attempt::edit_cage_policy_from_packet(&packet.to_string(), "gap-1")?;

    // A missing repository is unknown, never a clean tree.
    let Err(_error) = dirty_paths_outside_surface(&root.join("missing"), &policy) else {
        return Err("missing repository was treated as clean".to_string());
    };

    // Clean tree: nothing to commit, so the start prints bare.
    assert!(dirty_paths_outside_surface(&root, &policy)?.is_empty());

    // The selected test file is the only dirty path the start allows.
    std::fs::write(root.join("tests/test_pricing.py"), "y = 2\n")
        .map_err(|error| format!("write test failed: {error}"))?;
    assert!(dirty_paths_outside_surface(&root, &policy)?.is_empty());
    // A second test-looking file is NOT allowed: the start refuses it.
    std::fs::write(root.join("tests/conftest.py"), "z = 2\n")
        .map_err(|error| format!("write conftest failed: {error}"))?;
    assert_eq!(
        dirty_paths_outside_surface(&root, &policy)?,
        ["tests/conftest.py"]
    );
    std::fs::write(root.join("pricing.py"), "x = 2\n")
        .map_err(|error| format!("write production failed: {error}"))?;
    run_git(&root, &["add", "pricing.py"])?;
    assert_eq!(
        dirty_paths_outside_surface(&root, &policy)?,
        ["pricing.py", "tests/conftest.py"]
    );
    // A deleted tracked production file also differs from HEAD, and the
    // start refuses it, so it is named too.
    std::fs::remove_file(root.join("util.py"))
        .map_err(|error| format!("delete util.py failed: {error}"))?;
    assert_eq!(
        dirty_paths_outside_surface(&root, &policy)?,
        ["pricing.py", "tests/conftest.py", "util.py"]
    );
    // A tracked file whose name looks like a glob is named literally.
    std::fs::write(root.join("src/[ab].py"), "g = 2\n")
        .map_err(|error| format!("write glob-named file failed: {error}"))?;
    assert_eq!(
        dirty_paths_outside_surface(&root, &policy)?,
        ["pricing.py", "src/[ab].py", "tests/conftest.py", "util.py"]
    );
    Ok(())
}

#[test]
fn dirty_origin_requires_captured_revisions_and_resolvable_git() -> Result<(), String> {
    let Err(_error) = resolved_dirty_origin(Path::new("."), None) else {
        return Err("missing revisions were accepted".to_string());
    };
    let revisions = crate::analysis::AnalyzedRevisions {
        base_ref: "HEAD".to_string(),
        base_commit: Some("a".repeat(40)),
        merge_base_commit: None,
        loaded_diff_origin: None,
        head_commit: Some("b".repeat(40)),
        working_tree: true,
        ..Default::default()
    };
    let Err(_error) = resolved_dirty_origin(Path::new("."), Some(&revisions)) else {
        return Err("missing origin was accepted".to_string());
    };
    Ok(())
}

/// #10698, #13947: the commit hint is spelled relative to the analyzed
/// root exactly once, even when the root is a subdirectory of the
/// repository.
#[test]
fn commit_hint_paths_are_relative_to_a_subdirectory_root() -> Result<(), String> {
    use crate::testing::fixture_git::fixture_git_ok as run_git;

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| format!("test clock failed: {error}"))?
        .as_nanos();
    let repo = std::env::temp_dir().join(format!(
        "ripr-task-first-subdir-hint-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(repo.join("svc"))
        .map_err(|error| format!("create {} failed: {error}", repo.display()))?;
    let repo = repo
        .canonicalize()
        .map_err(|error| format!("canonicalize {} failed: {error}", repo.display()))?;
    let _guard = TempRootGuard { root: repo.clone() };
    run_git(&repo, &["init"])?;
    run_git(
        &repo,
        &["config", "user.email", "ripr-test@example.invalid"],
    )?;
    run_git(&repo, &["config", "user.name", "RIPR Test"])?;
    for file in ["pricing.py", "svc/pricing.py"] {
        std::fs::write(repo.join(file), "x = 1\n")
            .map_err(|error| format!("write {file} failed: {error}"))?;
    }
    run_git(&repo, &["add", "."])?;
    run_git(&repo, &["commit", "--no-gpg-sign", "-m", "initial"])?;
    for file in ["pricing.py", "svc/pricing.py"] {
        std::fs::write(repo.join(file), "x = 2\n")
            .map_err(|error| format!("rewrite {file} failed: {error}"))?;
    }

    let packet = serde_json::json!({
        "packets": [{
            "seam_id": "gap-1",
            "allowed_edit_surface": ["tests/test_pricing.py"],
            "forbidden_files": ["pricing.py"],
            "recommended_test": {"file": "tests/test_pricing.py", "name": "tests/test_pricing.py::t"}
        }]
    });
    let policy =
        crate::app::repair_attempt::edit_cage_policy_from_packet(&packet.to_string(), "gap-1")?;

    let mut paths = dirty_paths_outside_surface(&repo.join("svc"), &policy)?;
    paths.sort();
    assert_eq!(
        paths,
        vec!["../pricing.py".to_string(), "pricing.py".to_string()],
        "the root's own file is spelled root-relative once and the repo-level namesake outside it as ../"
    );
    Ok(())
}

/// Implicit continue skips trust-bound awaiting attempts: the façade
/// passes no edit authorization, so they can never continue on this
/// route. The attempts are minted by the attempt authority itself,
/// so the store and its commitments are exactly what production
/// reads; only the selector's exclusion is under test.
#[test]
fn implicit_continue_skips_trust_bound_attempts() -> Result<(), String> {
    use crate::app::python_repair_binding::BINDING_ARTIFACT_ROLE;
    use crate::app::repair_attempt::{
        BeforeArtifactSource, BeginRepairAttemptOptions, begin_repair_attempt_with,
        edit_cage_policy_from_packet, write_edit_cage_baseline,
    };
    use crate::testing::fixture_git::fixture_git_ok as run_git;

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| format!("test clock failed: {error}"))?
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ripr-task-first-trust-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root)
        .map_err(|error| format!("create {} failed: {error}", root.display()))?;
    let root = root
        .canonicalize()
        .map_err(|error| format!("canonicalize {} failed: {error}", root.display()))?;
    let _guard = TempRootGuard { root: root.clone() };
    run_git(&root, &["init"])?;
    run_git(
        &root,
        &["config", "user.email", "ripr-test@example.invalid"],
    )?;
    run_git(&root, &["config", "user.name", "RIPR Test"])?;
    std::fs::write(root.join("README.md"), "# test\n")
        .map_err(|error| format!("write README failed: {error}"))?;
    run_git(&root, &["add", "."])?;
    run_git(&root, &["commit", "--no-gpg-sign", "-m", "initial"])?;

    let before = root.join("before.json");
    std::fs::write(&before, "{}").map_err(|error| format!("write before failed: {error}"))?;
    let binding = root.join("binding.json");
    std::fs::write(&binding, "{}").map_err(|error| format!("write binding failed: {error}"))?;
    let baseline = root.join("baseline.json");
    let policy = edit_cage_policy_from_packet(
        r#"{"seam_id":"seam:plain","allowed_edit_surface":["tests/target.rs"],"forbidden_files":[]}"#,
        "seam:plain",
    )?;
    write_edit_cage_baseline(&root, &baseline, &policy)?;
    let begin = |seam_id: &str, bound: bool| {
        let mut sources = vec![
            BeforeArtifactSource {
                role: "before_snapshot",
                path: &before,
            },
            BeforeArtifactSource {
                role: "edit_cage_baseline",
                path: &baseline,
            },
        ];
        if bound {
            sources.push(BeforeArtifactSource {
                role: BINDING_ARTIFACT_ROLE,
                path: &binding,
            });
        }
        begin_repair_attempt_with(BeginRepairAttemptOptions {
            root: &root,
            root_argument: &root,
            seam_id,
            sources: &sources,
            expected_repository_head: None,
            next_command_suffix: None,
            store: None,
        })
    };

    begin("seam:bound", true)?;
    match select_continue_attempt(&root, None)? {
        ContinueSelection::NoneAvailable {
            prepared,
            terminal,
            trust_bound,
        } => {
            if (prepared, terminal, trust_bound) != (0, 0, 1) {
                return Err(format!(
                    "a bound-only store must report one trust-bound attempt, got prepared={prepared} terminal={terminal} trust_bound={trust_bound}"
                ));
            }
        }
        _ => {
            return Err("a lone trust-bound attempt must not proceed implicitly".to_string());
        }
    }
    let unbound = begin("seam:plain", false)?;
    match select_continue_attempt(&root, None)? {
        ContinueSelection::Proceed { attempt_id }
            if attempt_id.as_str() == unbound.manifest.repair_attempt_id.as_str() => {}
        _ => {
            return Err("implicit continue must select the lone unbound attempt".to_string());
        }
    }
    // #13216: a second, genuinely ambiguous capture cannot grant a
    // trust-bound attempt an ordinary continuation or alter its binding.
    crate::testing::fixture_git::stage_case_collision_index_entries(&root)?;
    write_edit_cage_baseline(&root, &baseline, &policy)?;
    let limited_bound = begin("seam:limited-bound", true)?;
    let id = &limited_bound.manifest.repair_attempt_id;
    assert!(matches!(
        select_continue_attempt(&root, Some(id.as_str()))?,
        ContinueSelection::BaselineBlocked { .. }
    ));
    assert_eq!(
        load_repair_attempt_manifest_from(&root, None, id)?,
        limited_bound.manifest
    );
    Ok(())
}

/// #15488: the gap-bound branch of `RepairStartGate::check` applies the
/// exact-top-level gate before it returns the seam-inventory `None`, so a
/// gap-bound start under a subdirectory root refuses with the cage's own
/// reason instead of being admitted by the namespace shortcut.
#[test]
fn gap_bound_start_refuses_a_subdirectory_root() -> Result<(), String> {
    use crate::testing::fixture_git::fixture_git_ok as run_git;
    let root = std::env::temp_dir().join(format!(
        "ripr-gap-bound-subdir-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0)
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("sub")).map_err(|error| error.to_string())?;
    run_git(&root, &["init", "-q"])?;
    let gate = RepairStartGate::real(&root.join("sub"));
    let refusal = gate
        .check("gap:typescript:typescript_preview:abc123")
        .ok_or("a gap-bound start under a subdirectory root must refuse")?;
    if !refusal.reason.contains("not the exact Git top-level") {
        return Err(format!(
            "the refusal must name the exact-top-level rule: {}",
            refusal.reason
        ));
    }
    // Control: the same subject at the top-level is not refused by the
    // root gate (the seam-inventory shortcut still admits it).
    let top = RepairStartGate::real(&root);
    if top
        .check("gap:typescript:typescript_preview:abc123")
        .is_some()
    {
        return Err("a gap-bound start at the top-level must not hit the root gate".to_string());
    }
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}
