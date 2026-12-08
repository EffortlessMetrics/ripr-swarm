//! Versioned machine-readable command and workflow discovery.
//!
//! RIPR-SPEC-0190 / issue #4825 (command-discovery C4): `ripr help --json`
//! projects the accepted typed authorities — the C1 command catalog, the C2
//! metadata table, and the C3 workflow catalog — into one strict, byte-stable
//! JSON document. Issue #5066 adds the typed per-command 0/2/3 exit contract
//! so an orchestrator can branch without scraping `stop_states`. It
//! serializes existing catalog authority only: it never parses human help,
//! executes commands, inspects a repository, or strengthens any command or
//! workflow claim.
//!
//! Determinism and identity law (issue #4825): identical catalog inputs
//! produce byte-identical JSON across equivalent checkout roots, terminal
//! widths, color settings, locales, map order, and wall-clock time. Rows and
//! every string list are sorted by identity, the document carries no absolute
//! paths, PIDs, timestamps, or environment observations, and the catalog
//! digest is computed from the scoped catalog surface — commands, workflows,
//! and the catalog contract version — never from the product version,
//! document copy, rendered whitespace, human help constants, or the current
//! binary path.

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::cli::command_catalog::{
    CATALOG_CONTRACT_VERSION, CommandCatalogEntry, catalog, catalog_violations,
};
use crate::cli::command_metadata::{
    CommandExitContract, CommandMetadata, metadata, metadata_violations,
};
use crate::cli::workflow_catalog::{
    WorkflowCatalogEntry, WorkflowNext, workflow_catalog, workflow_catalog_violations,
};
use crate::output::gate::{GATE_STATUS_BLOCKED, GATE_STATUS_CONFIG_ERROR};

/// Schema version of the `help --json` document. Bump on any material shape
/// change to the DTO; the value is pinned by unit tests and documented in
/// `docs/OUTPUT_SCHEMA.md`.
pub(crate) const HELP_JSON_SCHEMA_VERSION: u64 = 5;

/// Top-level limitations of the machine document: what governs its identity
/// and what a consumer must not infer from it.
const DOCUMENT_LIMITATIONS: &[&str] = &[
    "ordering is explicit: commands and workflows sort by identity key, and every embedded string list is sorted",
    "the catalog digest covers the sorted command rows, workflow rows, and catalog contract version only; product version, human help wording, and renderer layout are excluded",
    "the document is advisory discovery data; it does not prove command outcomes or workflow success",
    "per-command exit objects name the typed 0/2/3 process contract from docs/EXIT_CODES.md; they do not prove a given invocation's status",
];

/// Explicit non-claims: the discovery route touches nothing outside the
/// static catalog tables.
const DOCUMENT_NON_CLAIMS: &[&str] = &[
    "does not execute commands or workflows",
    "does not run analysis, compilation, tests, or mutation",
    "does not spawn child processes, open the network, or start the LSP",
    "does not read git state, caches, or the filesystem beyond the binary itself",
    "does not write product artifacts or mutate the workspace",
];

#[derive(Serialize)]
struct HelpJsonDocument {
    schema_version: u64,
    product_version: &'static str,
    catalog_contract_version: &'static str,
    commands: Vec<CommandJsonRow>,
    workflows: Vec<WorkflowJsonRow>,
    catalog_digest: String,
    limitations: &'static [&'static str],
    non_claims: &'static [&'static str],
}

#[derive(Serialize)]
struct CommandJsonRow {
    id: &'static str,
    path: &'static str,
    class: &'static str,
    discovery: &'static str,
    relation: RelationJson,
    aliases: Vec<&'static str>,
    summary: &'static str,
    task: &'static str,
    workflows: Vec<&'static str>,
    operation: &'static str,
    cost: &'static str,
    effects: EffectsJson,
    primary_inputs: Vec<&'static str>,
    outputs: OutputsJson,
    state_target: Option<&'static str>,
    /// The exact spelling that makes this command print JSON on stdout, or
    /// null when it has none. `cli_help_json_flags` compares it to the
    /// command's own parsed help body (shared-body rows and four documented
    /// gaps exempt); it is not invoked at runtime by any test.
    accepts_json_flag: Option<&'static str>,
    /// True when the command writes JSON artifact files (a fixed
    /// `target/ripr/...json` path or `--out`), independent of any flag. It is
    /// not exclusive of `accepts_json_flag`: a command may do both (for example
    /// `check`, `pilot`), and many write artifacts with no JSON flag.
    writes_json_artifacts: bool,
    /// Flags parsed from the command's help body.
    flags: Vec<crate::cli::help_flags::FlagJson>,
    /// `own_help_body`, `leaf_section` (one subcommand of a shared-body family:
    /// flags are its usage line plus its own options section only, #14314),
    /// `shared_help_body` (flags are the union for a group whose leaves have
    /// no section mapping), or `no_help_body` (the command has no help body of its own, so an empty
    /// `flags` list says nothing about the flags it accepts).
    flags_scope: &'static str,
    example: &'static str,
    next_routes: Vec<&'static str>,
    stop_states: Vec<&'static str>,
    exit: ExitJson,
    limitations: &'static str,
    not_applicable_reason: Option<&'static str>,
}

/// C1 replacement/retirement relation, projected so machine consumers can
/// resolve a compatibility spelling to its canonical command and spot retired
/// rows without scraping human help.
#[derive(Serialize, Debug)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum RelationJson {
    Canonical,
    AliasOf { target: &'static str },
    Retired { replacement: Option<&'static str> },
}

#[derive(Serialize)]
struct EffectsJson {
    may_run_analysis: bool,
    may_compile: bool,
    may_run_tests: bool,
    may_run_mutation: bool,
    may_use_network: bool,
    may_start_child_process: bool,
}

#[derive(Serialize)]
struct OutputsJson {
    default: Option<&'static str>,
    optional: Vec<&'static str>,
}

/// Per-command process-exit contract. Numeric codes are the implemented
/// [`crate::cli::CommandError`] mapping; `kind` names the command-specific
/// branching an orchestrator must make without scraping `stop_states`.
#[derive(Serialize, Debug)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum ExitJson {
    CompletedOrFailed {
        completed: i32,
        could_not_complete: i32,
    },
    AdvisoryFindings {
        completed: i32,
        could_not_complete: i32,
        findings_including_exposed: i32,
        unsupported_input: i32,
        partial_with_limitations: i32,
    },
    GateEvaluate {
        completed: i32,
        config_error: i32,
        blocked: i32,
    },
    DecisionOrRefusal {
        completed: i32,
        could_not_complete: i32,
        decision_or_refusal: i32,
        stdout_on_refusal: &'static str,
    },
    ReceiptCheck {
        completed: i32,
        could_not_complete: i32,
        orphan_or_gap_mismatch: i32,
    },
    DoctorFindings {
        completed: i32,
        could_not_complete: i32,
        findings: i32,
    },
}

const fn str_bytes_eq(left: &str, right: &str) -> bool {
    let left = left.as_bytes();
    let right = right.as_bytes();
    if left.len() != right.len() {
        return false;
    }
    let mut index = 0;
    while index < left.len() {
        if left[index] != right[index] {
            return false;
        }
        index += 1;
    }
    true
}

/// `ExitJson::GateEvaluate` serde keys must be the producer status tokens
/// `output::gate::top_level_status` writes and the CLI maps onto `CommandError`.
const GATE_EXIT_JSON_KEYS_MATCH_STATUS_TOKENS: () = {
    assert!(str_bytes_eq(GATE_STATUS_CONFIG_ERROR, "config_error"));
    assert!(str_bytes_eq(GATE_STATUS_BLOCKED, "blocked"));
};
const _: () = GATE_EXIT_JSON_KEYS_MATCH_STATUS_TOKENS;

fn exit_json(contract: CommandExitContract) -> ExitJson {
    use crate::cli::{EXIT_COMPLETED, EXIT_COULD_NOT_COMPLETE, EXIT_DECISION_OR_REFUSAL};
    match contract {
        CommandExitContract::CompletedOrFailed => ExitJson::CompletedOrFailed {
            completed: EXIT_COMPLETED,
            could_not_complete: EXIT_COULD_NOT_COMPLETE,
        },
        CommandExitContract::AdvisoryFindings => ExitJson::AdvisoryFindings {
            completed: EXIT_COMPLETED,
            could_not_complete: EXIT_COULD_NOT_COMPLETE,
            findings_including_exposed: EXIT_COMPLETED,
            unsupported_input: EXIT_COULD_NOT_COMPLETE,
            partial_with_limitations: EXIT_COMPLETED,
        },
        CommandExitContract::GateEvaluate => ExitJson::GateEvaluate {
            completed: EXIT_COMPLETED,
            config_error: EXIT_COULD_NOT_COMPLETE,
            blocked: EXIT_DECISION_OR_REFUSAL,
        },
        CommandExitContract::DecisionOrRefusal { stdout_on_refusal } => {
            ExitJson::DecisionOrRefusal {
                completed: EXIT_COMPLETED,
                could_not_complete: EXIT_COULD_NOT_COMPLETE,
                decision_or_refusal: EXIT_DECISION_OR_REFUSAL,
                stdout_on_refusal: stdout_on_refusal.as_str(),
            }
        }
        CommandExitContract::ReceiptCheck => ExitJson::ReceiptCheck {
            completed: EXIT_COMPLETED,
            could_not_complete: EXIT_COULD_NOT_COMPLETE,
            orphan_or_gap_mismatch: EXIT_COULD_NOT_COMPLETE,
        },
        CommandExitContract::DoctorFindings => ExitJson::DoctorFindings {
            completed: EXIT_COMPLETED,
            could_not_complete: EXIT_COULD_NOT_COMPLETE,
            findings: EXIT_DECISION_OR_REFUSAL,
        },
    }
}

#[derive(Serialize)]
struct WorkflowJsonRow {
    id: &'static str,
    aliases: Vec<&'static str>,
    command_tag: &'static str,
    purpose: &'static str,
    applicability: &'static str,
    prerequisites: Vec<&'static str>,
    first_command: &'static str,
    steps: Vec<WorkflowStepJson>,
    optional_steps: Vec<WorkflowStepJson>,
    result_families: Vec<WorkflowFamilyJson>,
    artifacts_read: Vec<&'static str>,
    artifacts_written: Vec<&'static str>,
    recovery: Vec<WorkflowRecoveryJson>,
    stop_conditions: Vec<&'static str>,
    advanced_alternatives: Vec<&'static str>,
    limitations: &'static str,
}

#[derive(Serialize)]
struct WorkflowStepJson {
    command: &'static str,
    role: &'static str,
    cost: &'static str,
    operation: &'static str,
    effects: EffectsJson,
    writes: Vec<&'static str>,
}

#[derive(Serialize)]
struct WorkflowFamilyJson {
    from: &'static str,
    family: &'static str,
    next: WorkflowNextJson,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum WorkflowNextJson {
    Command { command: &'static str },
    Stop { statement: &'static str },
    Limitation { statement: &'static str },
}

#[derive(Serialize)]
struct WorkflowRecoveryJson {
    when: &'static str,
    route: &'static str,
}

/// Fail-closed integrity check for the machine document (issue #4825 required
/// control 4 and 12): any catalog violation, a missing metadata join, or an
/// empty command/workflow surface fails before any document bytes exist.
fn document_violations(
    entries: &[CommandCatalogEntry],
    command_rows: &[CommandMetadata],
    workflows: &[WorkflowCatalogEntry],
) -> Vec<String> {
    let mut violations = catalog_violations(entries);
    violations.extend(metadata_violations(entries, command_rows));
    violations.extend(workflow_catalog_violations(
        entries,
        command_rows,
        workflows,
    ));
    if entries.is_empty() {
        violations.push("help --json cannot emit a document with zero command rows".to_string());
    }
    if workflows.is_empty() {
        violations.push("help --json cannot emit a document with zero workflow rows".to_string());
    }
    for entry in entries {
        if !command_rows.iter().any(|row| row.id == entry.id) {
            violations.push(format!(
                "help --json command row {:?} has no metadata projection",
                entry.id
            ));
        }
    }
    violations
}

fn sorted_strings(values: &[&'static str]) -> Vec<&'static str> {
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    sorted
}

fn command_row(
    entry: &CommandCatalogEntry,
    metadata_row: &CommandMetadata,
    workflows: &[WorkflowCatalogEntry],
) -> CommandJsonRow {
    let help_body = crate::cli::help::help_text_for(entry.path);
    let shared_body = help_body.is_some_and(|body| {
        crate::cli::command_catalog::catalog()
            .iter()
            .filter(|other| {
                crate::cli::help::help_text_for(other.path)
                    .is_some_and(|candidate| std::ptr::eq(candidate, body))
            })
            .count()
            > 1
    });
    let leaf_help = crate::cli::help_leaf::leaf_help(entry.path);
    // Gate's human page is shared. Its check section refers to evaluator
    // definitions for common flags, so retain their value and repeatability
    // metadata from the whole page, scoped to the invoked parser's section.
    let gate_owner = match entry.path {
        "gate" | "gate evaluate" => Some("gate evaluate"),
        "gate check" => Some("gate check"),
        _ => None,
    };
    let mut flags = leaf_help
        .as_deref()
        .or(help_body)
        .map_or_else(Vec::new, |body| {
            crate::cli::help_flags::flags_for(gate_owner.unwrap_or(entry.path), body)
        });
    if let (Some(owner), Some(body)) = (gate_owner, help_body) {
        let names = crate::cli::suggest::known_flags(owner, body);
        flags.retain(|flag| names.contains(&flag.name.as_str()));
    }
    let mut workflow_ids: Vec<_> = workflows
        .iter()
        .filter(|workflow| {
            workflow
                .steps
                .iter()
                .chain(workflow.optional_steps)
                .any(|step| step.command == entry.id)
        })
        .map(|workflow| workflow.id)
        .collect();
    workflow_ids.sort_unstable();
    CommandJsonRow {
        id: entry.id,
        path: entry.path,
        class: entry.class.as_str(),
        discovery: entry.discovery.as_str(),
        relation: match entry.relation {
            crate::cli::command_catalog::CommandRelation::Canonical => RelationJson::Canonical,
            crate::cli::command_catalog::CommandRelation::AliasOf(target) => {
                RelationJson::AliasOf { target }
            }
            crate::cli::command_catalog::CommandRelation::Retired { replacement } => {
                RelationJson::Retired { replacement }
            }
        },
        aliases: sorted_strings(entry.aliases),
        summary: metadata_row.summary,
        task: metadata_row.task,
        workflows: workflow_ids,
        operation: metadata_row.operation.as_str(),
        cost: metadata_row.cost.as_str(),
        effects: EffectsJson {
            may_run_analysis: metadata_row.effects.may_run_analysis,
            may_compile: metadata_row.effects.may_compile,
            may_run_tests: metadata_row.effects.may_run_tests,
            may_run_mutation: metadata_row.effects.may_run_mutation,
            may_use_network: metadata_row.effects.may_use_network,
            may_start_child_process: metadata_row.effects.may_start_child_process,
        },
        primary_inputs: sorted_strings(metadata_row.primary_inputs),
        outputs: OutputsJson {
            default: metadata_row.outputs.default,
            optional: sorted_strings(metadata_row.outputs.optional),
        },
        state_target: metadata_row.state_target,
        accepts_json_flag: metadata_row.accepts_json_flag.spelling(),
        writes_json_artifacts: metadata_row.writes_json_artifacts,
        flags,
        flags_scope: if help_body.is_none() {
            "no_help_body"
        } else if leaf_help.is_some() || gate_owner.is_some() {
            "leaf_section"
        } else if shared_body {
            "shared_help_body"
        } else {
            "own_help_body"
        },
        example: metadata_row.example,
        next_routes: sorted_strings(metadata_row.next_routes),
        stop_states: sorted_strings(metadata_row.stop_states),
        exit: exit_json(metadata_row.exit),
        limitations: metadata_row.limitations,
        not_applicable_reason: metadata_row.not_applicable_reason,
    }
}

fn step_json(
    workflow_step: &crate::cli::workflow_catalog::WorkflowStep,
    command_rows: &[CommandMetadata],
) -> Result<WorkflowStepJson, String> {
    // The step's narrowable flags come from the workflow row itself; the
    // remaining flags come from the supplied C2 metadata row of the step's
    // command (the C3 mirror validator already proved the narrowable flags
    // agree). Reading the supplied table — never the production global —
    // keeps synthetic documents self-consistent.
    let Some(command_row) = command_rows
        .iter()
        .find(|row| row.id == workflow_step.command)
    else {
        return Err(format!(
            "help --json lost step command row {:?}",
            workflow_step.command
        ));
    };
    Ok(WorkflowStepJson {
        command: workflow_step.command,
        role: workflow_step.role,
        cost: workflow_step.cost.as_str(),
        operation: workflow_step.operation.as_str(),
        effects: EffectsJson {
            may_run_analysis: command_row.effects.may_run_analysis,
            may_compile: workflow_step.may_compile,
            may_run_tests: workflow_step.may_run_tests,
            may_run_mutation: command_row.effects.may_run_mutation,
            may_use_network: command_row.effects.may_use_network,
            may_start_child_process: workflow_step.may_start_child_process,
        },
        writes: sorted_strings(workflow_step.writes),
    })
}

fn workflow_row(
    row: &WorkflowCatalogEntry,
    command_rows: &[CommandMetadata],
) -> Result<WorkflowJsonRow, String> {
    Ok(WorkflowJsonRow {
        id: row.id,
        aliases: sorted_strings(row.aliases),
        command_tag: row.command_tag,
        purpose: row.purpose,
        applicability: row.applicability,
        prerequisites: sorted_strings(row.prerequisites),
        first_command: row.first_command,
        steps: row
            .steps
            .iter()
            .map(|step| step_json(step, command_rows))
            .collect::<Result<Vec<_>, String>>()?,
        optional_steps: row
            .optional_steps
            .iter()
            .map(|step| step_json(step, command_rows))
            .collect::<Result<Vec<_>, String>>()?,
        result_families: row
            .result_families
            .iter()
            .map(|family| WorkflowFamilyJson {
                from: family.from,
                family: family.family,
                next: match family.next {
                    WorkflowNext::Command(command) => WorkflowNextJson::Command { command },
                    WorkflowNext::Terminal(statement) => WorkflowNextJson::Stop { statement },
                    WorkflowNext::Limitation(statement) => {
                        WorkflowNextJson::Limitation { statement }
                    }
                },
            })
            .collect(),
        artifacts_read: sorted_strings(row.artifacts_read),
        artifacts_written: sorted_strings(row.artifacts_written),
        recovery: row
            .recovery
            .iter()
            .map(|route| WorkflowRecoveryJson {
                when: route.when,
                route: route.route,
            })
            .collect(),
        stop_conditions: sorted_strings(row.stop_conditions),
        advanced_alternatives: sorted_strings(row.advanced_alternatives),
        limitations: row.limitations,
    })
}

fn build_document(
    entries: &[CommandCatalogEntry],
    command_rows: &[CommandMetadata],
    workflows: &[WorkflowCatalogEntry],
) -> Result<HelpJsonDocument, String> {
    let violations = document_violations(entries, command_rows, workflows);
    if !violations.is_empty() {
        return Err(format!(
            "help --json catalog integrity failed: {violations:?}; report this as a ripr bug with the command you ran"
        ));
    }

    let mut commands: Vec<CommandJsonRow> = entries
        .iter()
        .map(|entry| {
            // Integrity above proves the join exists; keep the lookup local to
            // the projection so a row can never be silently dropped.
            let metadata_row = command_rows
                .iter()
                .find(|row| row.id == entry.id)
                .ok_or_else(|| format!("help --json lost command row {:?}", entry.id))?;
            Ok(command_row(entry, metadata_row, workflows))
        })
        .collect::<Result<Vec<_>, String>>()?;
    commands.sort_by(|left, right| left.id.cmp(right.id));

    let mut workflow_rows: Vec<WorkflowJsonRow> = workflows
        .iter()
        .map(|row| workflow_row(row, command_rows))
        .collect::<Result<Vec<_>, String>>()?;
    workflow_rows.sort_by(|left, right| left.id.cmp(right.id));

    let mut document = HelpJsonDocument {
        schema_version: HELP_JSON_SCHEMA_VERSION,
        product_version: env!("CARGO_PKG_VERSION"),
        catalog_contract_version: CATALOG_CONTRACT_VERSION,
        commands,
        workflows: workflow_rows,
        catalog_digest: String::new(),
        limitations: DOCUMENT_LIMITATIONS,
        non_claims: DOCUMENT_NON_CLAIMS,
    };

    // The digest is catalog identity: it covers the sorted command and
    // workflow rows plus the catalog contract version, and never reads the
    // product version, schema version, document copy, rendered whitespace,
    // human help constants, or the current binary path (issue #4825
    // determinism and identity law). A package release therefore remints
    // `product_version` without moving the catalog digest.
    document.catalog_digest = catalog_digest(&document)?;
    Ok(document)
}

/// The scoped digest input: exactly the governed catalog surface, serialized
/// with the same deterministic field order as the document itself.
#[derive(Serialize)]
struct CatalogDigestInput<'a> {
    catalog_contract_version: &'static str,
    commands: &'a [CommandJsonRow],
    workflows: &'a [WorkflowJsonRow],
}

fn catalog_digest(document: &HelpJsonDocument) -> Result<String, String> {
    let input = CatalogDigestInput {
        catalog_contract_version: document.catalog_contract_version,
        commands: &document.commands,
        workflows: &document.workflows,
    };
    let serialized = serde_json::to_string(&input)
        .map_err(|error| format!("help --json digest serialization failed: {error}; report this as a ripr bug with the command you ran"))?;
    Ok(sha256_hex(serialized.as_bytes()))
}

fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;

    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// Render the complete `help --json` document as one JSON line. Fails closed:
/// any catalog integrity failure returns an error before any bytes are
/// produced, so stdout can never carry a plausible partial document.
pub(crate) fn render_help_json() -> Result<String, String> {
    let document = build_document(catalog(), metadata(), workflow_catalog())?;
    serde_json::to_string(&document)
        .map_err(|error| format!("help --json serialization failed: {error}; report this as a ripr bug with the command you ran"))
}

/// `ripr help --json`: emit the document on stdout. The document is built in
/// full before printing; a broken catalog fails here with nothing on stdout.
pub(crate) fn print_help_json() -> Result<(), String> {
    let document = render_help_json()?;
    println!("{document}");
    Ok(())
}

#[cfg(test)]
mod tests;
