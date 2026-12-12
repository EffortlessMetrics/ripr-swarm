#![cfg(not(ripr_lib_test_skip = "cli"))]
use super::*;
use crate::cli::help;

/// The eight task rows the hierarchy documentation pins, kept in sync with
/// `assert_doc_command_routes` in `crates/ripr/tests/cli_help_hierarchy.rs`.
const PINNED_TASK_ROUTES: &[(&str, &str)] = &[
    ("Inspect one change", "check"),
    ("Explore the repository", "pilot"),
    ("Repair a selected Rust gap", "repair"),
    ("Resume a repair", "status"),
    ("Compose PR evidence", "first-pr"),
    ("Add advisory CI", "init"),
    ("Diagnose setup", "doctor"),
    ("Record result usefulness", "feedback record"),
];

fn with_mutated_row(
    id: &str,
    mutate: impl FnOnce(&mut CommandMetadata),
) -> Result<Vec<CommandMetadata>, String> {
    let mut rows = METADATA.to_vec();
    let Some(row) = rows.iter_mut().find(|row| row.id == id) else {
        return Err(format!("fixture row {id} missing"));
    };
    mutate(row);
    Ok(rows)
}

fn expect_single_violation(rows: &[CommandMetadata], needle: &str) -> Result<(), String> {
    let violations = metadata_violations(catalog(), rows);
    if violations.len() == 1 && violations[0].contains(needle) {
        return Ok(());
    }
    Err(format!(
        "expected exactly one {needle:?} violation, got {violations:?}"
    ))
}

#[test]
fn production_table_is_complete_and_consistent() -> Result<(), String> {
    let violations = metadata_violations(catalog(), metadata());
    if violations.is_empty() {
        return Ok(());
    }
    Err(format!("production metadata violations: {violations:?}"))
}

/// #5266: the catalog is the authority a machine consumer consults, so
/// the `help` row must not report no JSON flag for the very
/// route (`ripr help --json`, RIPR-SPEC-0190) that emits the catalog.
/// Pinning it here keeps the row from drifting back behind the parser,
/// which accepts `help --json` (`command.rs`).
#[test]
fn help_row_reports_its_machine_catalog_route() -> Result<(), String> {
    let row = metadata()
        .iter()
        .find(|row| row.id == "cmd:help")
        .ok_or("cmd:help has no metadata row")?;
    if row.accepts_json_flag != JsonFlag::Json {
        return Err(
            "cmd:help must declare `--json` while `ripr help --json` emits the \
                 versioned machine catalog"
                .to_string(),
        );
    }
    if !row.limitations.contains("--json") {
        return Err(format!(
            "cmd:help limitations {:?} do not name the --json catalog route",
            row.limitations
        ));
    }
    if !row.summary.contains("machine catalog") {
        return Err(format!(
            "cmd:help summary {:?} still omits the machine catalog route",
            row.summary
        ));
    }
    Ok(())
}

#[test]
fn pilot_row_declares_its_exact_json_spelling() -> Result<(), String> {
    // #7428: `ripr pilot --format json` emits the packet summary on stdout.
    let row = metadata()
        .iter()
        .find(|row| row.id == "cmd:pilot")
        .ok_or("cmd:pilot has no metadata row")?;
    // `pilot --json` exits 2: the catalog must not claim the other spelling.
    if row.accepts_json_flag != JsonFlag::FormatJson {
        return Err(
            "cmd:pilot must declare `--format json` (not `--json`): `ripr pilot \
                 --format json` emits the summary document"
                .to_string(),
        );
    }
    Ok(())
}

#[test]
fn every_public_catalog_row_is_described() -> Result<(), String> {
    // Required control 1: no public-facing catalog row may sit between
    // "has metadata" and "explicitly not applicable" without a row.
    let mut undescribed = Vec::new();
    for entry in catalog() {
        let needs_metadata = matches!(
            entry.class,
            CommandClass::Public | CommandClass::Compatibility | CommandClass::Advanced
        );
        if needs_metadata && metadata_for(entry).is_none() {
            undescribed.push(entry.id);
        }
    }
    if undescribed.is_empty() {
        return Ok(());
    }
    Err(format!("undescribed public rows: {undescribed:?}"))
}

#[test]
fn readonly_row_declaring_a_product_write_is_rejected() -> Result<(), String> {
    let rows = with_mutated_row("cmd:cache.status", |row| {
        row.outputs.default = Some("target/ripr/reports/cache-status.json");
    })?;
    expect_single_violation(&rows, "read-only but declares product writes")
}

#[test]
fn write_claim_without_an_output_role_is_rejected() -> Result<(), String> {
    let rows = with_mutated_row("cmd:explain", |row| {
        row.outputs.default = None;
    })?;
    expect_single_violation(&rows, "writes artifacts but declares no output role")
}

#[test]
fn state_change_without_a_state_target_is_rejected() -> Result<(), String> {
    let rows = with_mutated_row("cmd:baseline.create", |row| {
        row.state_target = None;
    })?;
    expect_single_violation(&rows, "changes state but omits its state target")
}

#[test]
fn mutation_claim_is_rejected_everywhere() -> Result<(), String> {
    let rows = with_mutated_row("cmd:check", |row| {
        row.effects.may_run_mutation = true;
    })?;
    expect_single_violation(&rows, "claims may_run_mutation")
}

#[test]
fn projection_cost_with_analysis_work_is_rejected() -> Result<(), String> {
    let rows = with_mutated_row("cmd:check", |row| {
        row.cost = CommandCost::Small;
    })?;
    expect_single_violation(&rows, "projection-cost but claims analysis work")
}

#[test]
fn test_run_without_its_compile_is_rejected() -> Result<(), String> {
    let rows = with_mutated_row("cmd:check", |row| {
        row.effects.may_run_tests = true;
    })?;
    expect_single_violation(&rows, "runs tests without the compile")
}

#[test]
fn next_route_outside_the_catalog_is_rejected() -> Result<(), String> {
    let rows = with_mutated_row("cmd:check", |row| {
        row.next_routes = &["not-a-command"];
    })?;
    expect_single_violation(&rows, "is not a catalog path")
}

#[test]
fn runtime_mutation_claim_token_in_summary_is_rejected() -> Result<(), String> {
    let rows = with_mutated_row("cmd:check", |row| {
        row.summary = "reports survived mutants"; // ripr-allow: static-language: contradiction fixture must name a prohibited token to prove the validator rejects it
    })?;
    expect_single_violation(&rows, "uses runtime-mutation claim token")
}

#[test]
fn gate_evaluate_row_cannot_drop_the_blocked_decision_exit() -> Result<(), String> {
    let rows = with_mutated_row("cmd:gate.evaluate", |row| {
        row.exit = EXIT_COMPLETED_OR_FAILED;
    })?;
    expect_single_violation(&rows, "contradicts the implemented mapping")
}

#[test]
fn gate_check_row_cannot_drop_the_blocked_decision_exit() -> Result<(), String> {
    let rows = with_mutated_row("cmd:gate.check", |row| {
        row.exit = EXIT_COMPLETED_OR_FAILED;
    })?;
    expect_single_violation(&rows, "contradicts the implemented mapping")
}

#[test]
fn ci_packet_row_cannot_drop_the_blocked_gate_exit() -> Result<(), String> {
    let rows = with_mutated_row("cmd:reports.ci-packet", |row| {
        row.exit = EXIT_COMPLETED_OR_FAILED;
    })?;
    expect_single_violation(&rows, "contradicts the implemented mapping")
}

#[test]
fn check_row_cannot_drop_advisory_findings() -> Result<(), String> {
    let rows = with_mutated_row("cmd:check", |row| {
        row.exit = EXIT_COMPLETED_OR_FAILED;
    })?;
    expect_single_violation(&rows, "contradicts the implemented mapping")
}

#[test]
fn agent_verify_row_cannot_claim_stdout_document_on_refusal() -> Result<(), String> {
    let rows = with_mutated_row("cmd:agent.verify", |row| {
        row.exit = EXIT_TYPED_REFUSAL_STDOUT_DOCUMENT;
    })?;
    expect_single_violation(&rows, "contradicts the implemented mapping")
}

#[test]
fn receipt_check_row_cannot_claim_a_decision_exit() -> Result<(), String> {
    let rows = with_mutated_row("cmd:receipt.check", |row| {
        row.exit = EXIT_TYPED_REFUSAL_EMPTY_STDOUT;
    })?;
    expect_single_violation(&rows, "contradicts the implemented mapping")
}

#[test]
fn unrelated_row_cannot_claim_gate_evaluate_exits() -> Result<(), String> {
    let rows = with_mutated_row("cmd:help", |row| {
        row.exit = EXIT_GATE_EVALUATE;
    })?;
    expect_single_violation(&rows, "is not an orchestrator-branching command")
}

#[test]
fn human_surfaces_agree_with_the_typed_tables() -> Result<(), String> {
    let (help, help_all) = help::discovery_surfaces();
    let violations = human_projection_violations(help, help_all);
    if violations.is_empty() {
        return Ok(());
    }
    Err(format!("human projection violations: {violations:?}"))
}

#[test]
fn duplicated_help_all_listing_line_is_reported() -> Result<(), String> {
    // The same path may appear on distinct lines (agent repair phases,
    // rerun selectors); an identical line twice is inventory drift.
    let help_all = "Setup:\n  ripr check --base REV  Analyze the diff.\n  ripr check --base REV  Analyze the diff.\nWhat it does:\n";
    let violations = human_projection_violations("ripr", help_all);
    if violations
        .iter()
        .any(|violation| violation.contains("lists the identical line twice"))
    {
        return Ok(());
    }
    Err(format!(
        "expected a duplicate-line violation, got: {violations:?}"
    ))
}

#[test]
fn hierarchy_doc_commands_resolve_to_catalog_rows() -> Result<(), String> {
    let doc = include_str!("../../../../../docs/COMMAND_HIERARCHY.md");
    let paths: Vec<&'static str> = catalog().iter().map(|entry| entry.path).collect();
    let mut violations = Vec::new();
    // Odd segments of a backtick split are code spans.
    for segment in doc.split('`').skip(1).step_by(2) {
        let Some(rest) = segment.strip_prefix("ripr ") else {
            continue;
        };
        let Some(path) = longest_catalog_prefix(rest, &paths) else {
            violations.push(format!("doc span has unknown command: {segment}"));
            continue;
        };
        let Some(entry) = catalog().iter().find(|entry| entry.path == path) else {
            violations.push(format!("doc span resolved without entry: {segment}"));
            continue;
        };
        if metadata_for(entry).is_none() {
            violations.push(format!("doc command {} has no metadata row", entry.id));
        }
    }
    if violations.is_empty() {
        return Ok(());
    }
    Err(format!("hierarchy doc violations: {violations:?}"))
}

#[test]
fn pinned_task_rows_match_the_hierarchy_doc_labels() -> Result<(), String> {
    let doc = include_str!("../../../../../docs/COMMAND_HIERARCHY.md");
    for (label, path) in PINNED_TASK_ROUTES {
        if !doc.contains(label) {
            return Err(format!("hierarchy doc no longer pins task label {label:?}"));
        }
        let Some(entry) = catalog().iter().find(|entry| entry.path == *path) else {
            return Err(format!("catalog path {path:?} missing"));
        };
        let Some(row) = metadata_for(entry) else {
            return Err(format!("{} has no metadata row", entry.id));
        };
        if row.task != *label {
            return Err(format!(
                "{} task {:?} does not match the doc label {label:?}",
                entry.path, row.task
            ));
        }
    }
    Ok(())
}

fn violations_for(rows: &[CommandMetadata]) -> Vec<String> {
    metadata_violations(catalog(), rows)
}

fn first_entry_of(
    class: CommandClass,
    want: impl Fn(&CommandCatalogEntry) -> bool,
) -> Result<&'static CommandCatalogEntry, String> {
    catalog()
        .iter()
        .find(|entry| entry.class == class && want(entry))
        .ok_or_else(|| format!("no catalog entry of class {class:?} matched"))
}

fn expect_some_violation(violations: &[String], needle: &str) -> Result<(), String> {
    if violations
        .iter()
        .any(|violation| violation.contains(needle))
    {
        return Ok(());
    }
    Err(format!(
        "expected a {needle:?} violation, got {violations:?}"
    ))
}

fn expect_no_violation(rows: &[CommandMetadata]) -> Result<(), String> {
    let violations = violations_for(rows);
    if violations.is_empty() {
        return Ok(());
    }
    Err(format!("unexpected violations: {violations:?}"))
}

#[test]
fn blank_not_applicable_reason_is_rejected() -> Result<(), String> {
    let rows = with_mutated_row("cmd:check", |row| {
        row.not_applicable_reason = Some("   ");
    })?;
    expect_single_violation(&rows, "not-applicable reason is blank")
}

#[test]
fn stated_not_applicable_reason_skips_content_checks() -> Result<(), String> {
    // A row with an explicit reason is exempt from the described-row
    // controls: an empty summary and a mutation claim raise nothing.
    let rows = with_mutated_row("cmd:check", |row| {
        row.not_applicable_reason = Some("covered by the parent route");
        row.summary = "";
        row.effects.may_run_mutation = true;
    })?;
    expect_no_violation(&rows)
}

#[test]
fn duplicate_metadata_identity_is_rejected() -> Result<(), String> {
    let mut rows = METADATA.to_vec();
    let Some(copy) = rows.iter().find(|row| row.id == "cmd:check").copied() else {
        return Err("cmd:check row missing".to_string());
    };
    rows.push(copy);
    expect_single_violation(&rows, "duplicate metadata identity \"cmd:check\"")
}

#[test]
fn row_without_a_catalog_entry_is_rejected() -> Result<(), String> {
    let mut rows = METADATA.to_vec();
    let Some(mut orphan) = rows.iter().find(|row| row.id == "cmd:check").copied() else {
        return Err("cmd:check row missing".to_string());
    };
    orphan.id = "cmd:not-in-the-catalog";
    rows.push(orphan);
    expect_single_violation(&rows, "cmd:not-in-the-catalog has no catalog entry")
}

#[test]
fn dropping_a_public_row_is_reported_as_missing_metadata() -> Result<(), String> {
    let rows: Vec<CommandMetadata> = METADATA
        .iter()
        .filter(|row| row.id != "cmd:check")
        .copied()
        .collect();
    expect_single_violation(&rows, "cmd:check (check) has no metadata")
}

#[test]
fn empty_and_multiline_summaries_are_rejected() -> Result<(), String> {
    let blank = with_mutated_row("cmd:check", |row| row.summary = "  ")?;
    expect_single_violation(&blank, "summary is empty or multi-line")?;
    let multi = with_mutated_row("cmd:check", |row| row.summary = "first line\nsecond line")?;
    expect_single_violation(&multi, "summary is empty or multi-line")
}

#[test]
fn empty_task_unknown_workflow_and_empty_limitations_are_rejected() -> Result<(), String> {
    let task = with_mutated_row("cmd:check", |row| row.task = " ")?;
    expect_single_violation(&task, "task is empty")?;
    let tag = with_mutated_row("cmd:check", |row| row.workflows = &["not-a-workflow"])?;
    expect_single_violation(
        &tag,
        "workflow tag \"not-a-workflow\" is not in WORKFLOW_TAGS",
    )?;
    let limits = with_mutated_row("cmd:check", |row| row.limitations = "")?;
    expect_single_violation(&limits, "limitations are empty")
}

#[test]
fn example_must_start_with_the_catalog_path() -> Result<(), String> {
    let rows = with_mutated_row("cmd:check", |row| row.example = "ripr diff --base main")?;
    expect_single_violation(&rows, "does not start with \"ripr check\"")
}

#[test]
fn explain_example_names_selector_forms_not_a_fake_id() -> Result<(), String> {
    let row = METADATA
        .iter()
        .find(|row| row.id == "cmd:explain")
        .ok_or("cmd:explain row missing")?;
    if row.example.contains("ABC123") {
        return Err(format!(
            "explain example is a literal fake id: {}",
            row.example
        ));
    }
    if !row.example.contains("<finding-id|file:line>") {
        return Err(format!(
            "explain example does not name the selector forms: {}",
            row.example
        ));
    }
    Ok(())
}

#[test]
fn every_banned_claim_token_is_rejected_in_summary_and_limitations() -> Result<(), String> {
    for token in BANNED_CLAIM_TOKENS {
        let in_summary = with_mutated_row("cmd:check", |row| {
            row.summary = Box::leak(format!("reports {token} output").into_boxed_str());
        })?;
        expect_some_violation(
            &violations_for(&in_summary),
            &format!("claim token {token:?}"),
        )?;
        let in_limitations = with_mutated_row("cmd:check", |row| {
            row.limitations = Box::leak(format!("never {token}").into_boxed_str());
        })?;
        expect_some_violation(
            &violations_for(&in_limitations),
            &format!("claim token {token:?}"),
        )?;
    }
    Ok(())
}

#[test]
fn read_only_row_declaring_a_state_target_is_rejected() -> Result<(), String> {
    let rows = with_mutated_row("cmd:cache.status", |row| {
        row.state_target = Some("target/ripr/cache");
    })?;
    expect_single_violation(&rows, "read-only but declares a state target")
}

#[test]
fn read_only_row_declaring_only_optional_outputs_is_rejected() -> Result<(), String> {
    let rows = with_mutated_row("cmd:cache.status", |row| {
        row.outputs.optional = &["target/ripr/reports/extra.json"];
    })?;
    expect_single_violation(&rows, "read-only but declares product writes")
}

#[test]
fn writing_row_with_only_optional_outputs_is_accepted() -> Result<(), String> {
    let rows = with_mutated_row("cmd:explain", |row| {
        row.outputs.default = None;
        row.outputs.optional = &["--out PATH report"];
    })?;
    expect_no_violation(&rows)
}

#[test]
fn compile_or_test_effect_with_projection_cost_is_rejected() -> Result<(), String> {
    let needle = "compiles or runs tests but claims projection-only cost";
    let compile = with_mutated_row("cmd:cache.status", |row| {
        row.cost = CommandCost::Small;
        row.effects.may_compile = true;
    })?;
    expect_single_violation(&compile, needle)?;
    let tests = with_mutated_row("cmd:cache.status", |row| {
        row.cost = CommandCost::Small;
        row.effects.may_compile = true;
        row.effects.may_run_tests = true;
    })?;
    expect_single_violation(&tests, needle)
}

#[test]
fn exit_contract_table_names_every_orchestrator_branching_command() -> Result<(), String> {
    let expected: &[(&str, CommandExitContract)] = &[
        ("cmd:check", EXIT_ADVISORY_FINDINGS),
        ("cmd:diff", EXIT_ADVISORY_FINDINGS),
        ("cmd:gate", EXIT_GATE_EVALUATE),
        ("cmd:gate.evaluate", EXIT_GATE_EVALUATE),
        ("cmd:gate.check", EXIT_GATE_EVALUATE),
        ("cmd:agent.verify", EXIT_TYPED_REFUSAL_EMPTY_STDOUT),
        ("cmd:agent.start", EXIT_TYPED_REFUSAL_EMPTY_STDOUT),
        ("cmd:agent.card", EXIT_TYPED_REFUSAL_JSON_OPTIONAL_STDOUT),
        ("cmd:agent.stub", EXIT_TYPED_REFUSAL_JSON_OPTIONAL_STDOUT),
        ("cmd:agent.packet", EXIT_TYPED_REFUSAL_JSON_OPTIONAL_STDOUT),
        ("cmd:agent.repair", EXIT_TYPED_REFUSAL_JSON_OPTIONAL_STDOUT),
        ("cmd:repair", EXIT_TYPED_REFUSAL_JSON_OPTIONAL_STDOUT),
        ("cmd:continue", EXIT_TYPED_REFUSAL_JSON_OPTIONAL_STDOUT),
        (
            "cmd:agent.verify-execute",
            EXIT_TYPED_REFUSAL_STDOUT_DOCUMENT,
        ),
        ("cmd:receipt.check", EXIT_RECEIPT_CHECK),
        ("cmd:doctor", EXIT_DOCTOR_FINDINGS),
    ];
    for (id, contract) in expected {
        if required_exit_contract(id) != Some(*contract) {
            return Err(format!(
                "{id} requires {:?}, expected {contract:?}",
                required_exit_contract(id)
            ));
        }
    }
    for id in ["cmd:help", "cmd:explain", "cmd:not-a-command"] {
        if let Some(found) = required_exit_contract(id) {
            return Err(format!("{id} must have no special contract, got {found:?}"));
        }
    }
    Ok(())
}

#[test]
fn machine_tokens_are_pinned() -> Result<(), String> {
    let pairs = [
        (CommandOperation::ReadOnly.as_str(), "read-only"),
        (
            CommandOperation::WritesArtifacts.as_str(),
            "writes-artifacts",
        ),
        (CommandOperation::StateChanging.as_str(), "state-changing"),
        (CommandCost::Small.as_str(), "small"),
        (CommandCost::Analysis.as_str(), "analysis"),
        (CommandCost::Workspace.as_str(), "workspace"),
        (RefusalStdout::Empty.as_str(), "empty"),
        (RefusalStdout::Document.as_str(), "document"),
        (RefusalStdout::JsonOptional.as_str(), "json_optional"),
    ];
    for (actual, expected) in pairs {
        if actual != expected {
            return Err(format!("token {actual:?} drifted from {expected:?}"));
        }
    }
    Ok(())
}

#[test]
fn metadata_for_is_none_for_an_unmapped_entry() -> Result<(), String> {
    let entry = CommandCatalogEntry {
        id: "cmd:not-in-the-metadata-table",
        ..catalog()[0]
    };
    if metadata_for(&entry).is_some() {
        return Err("metadata_for matched an identity the table does not hold".to_string());
    }
    Ok(())
}

#[test]
fn marker_less_advanced_and_compatibility_listing_lines_are_reported() -> Result<(), String> {
    let advanced = first_entry_of(CommandClass::Advanced, |entry| {
        matches!(entry.relation, CommandRelation::Canonical)
    })?;
    let line = format!("  ripr {}  Does a thing.", advanced.path);
    let bare = format!("Setup:\n{line}\nWhat it does:\n");
    expect_some_violation(
        &human_projection_violations("ripr", &bare),
        "lacks its [advanced] marker",
    )?;
    let marked = format!("Setup:\n{line} [advanced]\nWhat it does:\n");
    expect_no_marker_violation(&human_projection_violations("ripr", &marked))?;

    let compat = first_entry_of(CommandClass::Compatibility, |_| true)?;
    let line = format!("  ripr {}  Legacy spelling.", compat.path);
    let bare = format!("Setup:\n{line}\nWhat it does:\n");
    expect_some_violation(
        &human_projection_violations("ripr", &bare),
        "lacks its [compatibility] marker",
    )
}

fn expect_no_marker_violation(violations: &[String]) -> Result<(), String> {
    if violations
        .iter()
        .any(|violation| violation.contains(" marker"))
    {
        return Err(format!("marked line still flagged: {violations:?}"));
    }
    Ok(())
}

#[test]
fn public_listing_line_with_a_non_public_marker_is_reported() -> Result<(), String> {
    let public = first_entry_of(CommandClass::Public, |entry| entry.path == "check")?;
    for marker in ["[advanced]", "[compatibility]"] {
        let help_all = format!(
            "Setup:\n  ripr {}  Analyze. {marker}\nWhat it does:\n",
            public.path
        );
        expect_some_violation(
            &human_projection_violations("ripr", &help_all),
            "carries a non-public class marker",
        )?;
    }
    Ok(())
}

#[test]
fn unknown_help_all_command_line_is_reported() -> Result<(), String> {
    let help_all = "Quick start:\n  ripr zzz-not-a-command --flag\n";
    expect_some_violation(
        &human_projection_violations("ripr", help_all),
        "help --all line routes to unknown command",
    )
}

#[test]
fn empty_help_all_omits_every_ordinary_row_but_help() -> Result<(), String> {
    let violations = human_projection_violations("ripr", "");
    expect_some_violation(&violations, "help --all omits cmd:check (check)")?;
    if violations
        .iter()
        .any(|violation| violation.contains("omits cmd:help"))
    {
        return Err("help documents itself and must never be reported omitted".to_string());
    }
    Ok(())
}

#[test]
fn family_umbrella_is_covered_by_a_child_listing_line() -> Result<(), String> {
    // `cache` dispatches to help and is documented through its children.
    let help_all = "Setup:\n  ripr cache status  Show cache.\n  ripr cache clear  Clear cache.\nWhat it does:\n";
    let violations = human_projection_violations("ripr", help_all);
    if violations
        .iter()
        .any(|violation| violation.contains("omits cmd:cache ("))
    {
        return Err(format!(
            "umbrella reported omitted despite children: {violations:?}"
        ));
    }
    expect_some_violation(&violations, "help --all omits cmd:check (check)")
}

#[test]
fn default_help_unknown_route_is_reported_only_inside_structured_blocks() -> Result<(), String> {
    let help = "Try this first:\n  ripr zzz-not-a-command\n\nProse mentioning ripr zzz-also-not-a-command here.\nMore:\n  ripr check --base REV\n";
    let violations = human_projection_violations(help, "");
    let unknown: Vec<&String> = violations
        .iter()
        .filter(|violation| violation.contains("default help routes to unknown command"))
        .collect();
    if unknown.len() != 1 || !unknown[0].contains("zzz-not-a-command") {
        return Err(format!(
            "expected exactly the structured unknown route, got {unknown:?}"
        ));
    }
    Ok(())
}

#[test]
fn concise_command_lines_stop_at_blank_lines_and_skip_prose() -> Result<(), String> {
    let help = "ripr overview\nTry this first:\n  ripr check --base REV\n  plain prose\n\n  ripr after-blank\nWhat are you trying to do?\n  Inspect  ripr check\n\nMore:\n  ripr help --all\n";
    let lines = concise_command_lines(help);
    let expected = vec![
        "  ripr check --base REV",
        "  Inspect  ripr check",
        "  ripr help --all",
    ];
    if lines != expected {
        return Err(format!("unexpected structured lines: {lines:?}"));
    }
    Ok(())
}

#[test]
fn longest_catalog_prefix_prefers_the_most_specific_path() -> Result<(), String> {
    let paths = ["cache", "cache status", "check"];
    if longest_catalog_prefix("cache status --json", &paths) != Some("cache status") {
        return Err("did not prefer the child path".to_string());
    }
    if longest_catalog_prefix("cache", &paths) != Some("cache") {
        return Err("did not fall back to the umbrella".to_string());
    }
    if longest_catalog_prefix("zzz", &paths).is_some() {
        return Err("unknown prefix resolved".to_string());
    }
    Ok(())
}

/// #11597: the repair/continue `stop_states` (the `help --json` surface)
/// name every refusal code of the typed enum, so a new code cannot ship
/// without them.
#[test]
fn repair_and_continue_stop_states_name_every_refusal_code() -> Result<(), String> {
    let stop_text = metadata()
        .iter()
        .filter(|row| {
            row.example.starts_with("ripr repair ") || row.example.starts_with("ripr continue")
        })
        .flat_map(|row| row.stop_states.iter().copied())
        .collect::<Vec<_>>()
        .join("\n");
    for code in crate::app::task_first::RepairRefusalCode::ALL {
        if !stop_text.contains(code.as_str()) {
            return Err(format!(
                "repair/continue stop_states do not name `{}`",
                code.as_str()
            ));
        }
    }
    Ok(())
}
