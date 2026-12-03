use crate::app::{CHECK_OUTPUT_SCHEMA_VERSION, CHECK_REFUSAL_SCHEMA_VERSION, CheckInput};
use crate::core_error::CoreError;
use crate::output::json::render_pretty_with_newline;
use crate::output::refusal::RefusalBlock;
use serde_json::{Value, json};

const CONFIG_INVALID_IDENTITY: &str = "config_invalid";
const DIFF_SCOPE_OVERSIZED_PREFIX: &str = "diff_scope_oversized:";
const DIFF_SCOPE_REPAIR_ROUTE: &str = "analysis/diff-scope-budget";
const REPO_SCOPE_OVERSIZED_PREFIX: &str = "repo_scope_oversized:";
const REPO_SCOPE_REPAIR_ROUTE: &str = "analysis/repo-scope-budget";

/// The refusal basis for a diff-scope guard error: which language's budget
/// actually fired (#10730). The preview guards name their env override in
/// the refusal text, so the basis derives from that name; every other
/// diff-scope refusal (Rust line/file guards) keeps `rust_diff_scope_budget`
/// exactly as before. The `--json` consumer must see the budget it can act
/// on — a Python refusal reporting a Rust basis would claim more than the
/// envelope enforces (evidence honesty). A refusal naming several limits
/// (the #13641 nothing-fits refusal) names the largest file's limit first,
/// so the basis follows the env named earliest in the message.
fn diff_scope_basis(error: &str) -> &'static str {
    [
        (
            crate::analysis::DIFF_CHANGED_RUST_LINE_LIMIT_ENV,
            "rust_diff_scope_budget",
        ),
        (
            crate::analysis::DIFF_CHANGED_PYTHON_LINE_LIMIT_ENV,
            "python_diff_scope_budget",
        ),
        (
            crate::analysis::DIFF_CHANGED_TYPESCRIPT_LINE_LIMIT_ENV,
            "typescript_diff_scope_budget",
        ),
    ]
    .into_iter()
    .filter_map(|(env, basis)| error.find(env).map(|position| (position, basis)))
    .min_by_key(|(position, _)| *position)
    .map_or("rust_diff_scope_budget", |(_, basis)| basis)
}

pub(crate) fn render_diff_scope_limited_check_json(
    input: &CheckInput,
    error: &str,
) -> Result<Option<String>, String> {
    if !is_diff_scope_oversized(error) && !is_repo_scope_oversized(error) {
        return Ok(None);
    }

    // Same non-consumable envelope for both scope guards (#2109 review):
    // only the scope identity differs.
    let (scope, run_status, basis, repair_route) = if is_repo_scope_oversized(error) {
        (
            "repo",
            "repo_scope_oversized",
            "rust_repo_scope_budget",
            REPO_SCOPE_REPAIR_ROUTE,
        )
    } else {
        (
            "diff",
            "diff_scope_oversized",
            diff_scope_basis(error),
            DIFF_SCOPE_REPAIR_ROUTE,
        )
    };

    let mut value = json!({
        "schema_version": CHECK_OUTPUT_SCHEMA_VERSION,
        "tool": "ripr",
        "mode": input.mode.as_str(),
        "root": crate::output::path::display_path(&input.root),
        "summary": {
            "changed_rust_files": 0,
            "probes": 0,
            "findings": 0,
            "exposed": 0,
            "weakly_exposed": 0,
            "reachable_unrevealed": 0,
            "no_static_path": 0,
            "infection_unknown": 0,
            "propagation_unknown": 0,
            "static_unknown": 0,
            "changed_files_by_language": []
        },
        "findings": [],
        "analysis_scope": {
            "scope": scope,
            "run_status": run_status,
            "basis": basis,
            "downstream_consumable": false,
            "limitation": run_status,
            "repair_route": repair_route
        },
        "run_limitations": [
            {
                "category": run_status,
                "run_status": run_status,
                "basis": basis,
                "downstream_consumable": false,
                "message": error,
                "repair_route": repair_route
            }
        ]
    });

    if let Some(base) = &input.base {
        value["base"] = json!(base);
    }
    // The shared refusal block (#11584) rides beside the frozen scope-guard
    // keys; `message` stays the guard's own diagnostic verbatim.
    RefusalBlock::from_prose(run_status, error).insert_into(&mut value);

    render_pretty_with_newline(&value, "limited check").map(Some)
}

fn is_diff_scope_oversized(error: &str) -> bool {
    error.trim_start().starts_with(DIFF_SCOPE_OVERSIZED_PREFIX)
}

fn is_repo_scope_oversized(error: &str) -> bool {
    error.trim_start().starts_with(REPO_SCOPE_OVERSIZED_PREFIX)
}

/// Invocation context a refusal envelope echoes (#7331). Each `--json`
/// command keys the shared envelope shape with its own `schema_version`;
/// `mode` appears only for commands that accept one, and no
/// caller-unsupplied value enters the document (RIPR-SPEC-0241).
pub(crate) struct RefusalEnvelopeContext<'a> {
    /// The refusing command's own schema version.
    pub(crate) schema_version: &'static str,
    /// The analysis scope the command would have run (`"diff"` or `"repo"`).
    pub(crate) scope: &'static str,
    /// The CLI mode label, for commands that accept `--mode`.
    pub(crate) mode: Option<&'static str>,
    pub(crate) root: &'a std::path::Path,
    pub(crate) base: Option<&'a str>,
}

/// Render the shared typed refusal document for a post-argv-parse failure
/// (#6834, generalized #7331).
///
/// Same envelope shape for every command — same keys, same zeroed summary,
/// same empty findings, same non-consumable treatment — so a JSON consumer
/// has one contract: the typed identity selects `run_status`/`category`/
/// `limitation` (and `basis`, which names the limiting condition), and the
/// human diagnostic rides in `message`. The identity comes from
/// [`CoreError::check_refusal`], matched structurally; this renderer never
/// inspects message text.
/// Build the shared refusal document value for a post-argv-parse failure
/// (#6834, generalized #7331).
///
/// Same envelope shape for every command — same keys, same zeroed summary,
/// same empty findings, same non-consumable treatment — so a JSON consumer
/// has one contract: the typed identity selects `run_status`/`category`/
/// `limitation` (and `basis`, which names the limiting condition), and the
/// human diagnostic rides in `message`. The identity comes from
/// [`CoreError::check_refusal`], matched structurally; this renderer never
/// inspects message text.
fn refusal_envelope_value(context: &RefusalEnvelopeContext<'_>, error: &CoreError) -> Value {
    let notice = machine_notice(error, context.root);
    let identity = notice.identity;
    let repair_route = notice.repair_route;
    let remedy = serde_json::to_value(&notice.remedy).unwrap_or(Value::Null);
    let message = notice.message;

    let mut value = json!({
        "schema_version": context.schema_version,
        "tool": "ripr",
        "root": crate::output::path::display_path(context.root),
        "summary": {
            "changed_rust_files": 0,
            "probes": 0,
            "findings": 0,
            "exposed": 0,
            "weakly_exposed": 0,
            "reachable_unrevealed": 0,
            "no_static_path": 0,
            "infection_unknown": 0,
            "propagation_unknown": 0,
            "static_unknown": 0,
            "changed_files_by_language": []
        },
        "findings": [],
        "analysis_scope": {
            "scope": context.scope,
            "run_status": identity,
            "basis": identity,
            "downstream_consumable": false,
            "limitation": identity,
            "repair_route": repair_route
        },
        "run_limitations": [
            {
                "category": identity,
                "run_status": identity,
                "basis": identity,
                "downstream_consumable": false,
                "message": message,
                "repair_route": repair_route,
                "remedy": remedy
            }
        ]
    });

    if let Some(mode) = context.mode {
        value["mode"] = json!(mode);
    }
    if let Some(base) = context.base {
        value["base"] = json!(base);
    }
    value
}

pub(crate) fn render_refusal_envelope(
    context: &RefusalEnvelopeContext<'_>,
    error: &CoreError,
) -> Result<String, String> {
    render_pretty_with_newline(&refusal_envelope_value(context, error), "limited check")
}

/// Render the `check --json` refusal document for a failure that is not one
/// of the two scope guards (#6834).
///
/// Delegates to [`render_refusal_envelope`] with the check output schema
/// version, so the check envelope keeps one builder with its sibling
/// commands (#7331) and stays byte-identical to the #6834 shape: same keys,
/// same zeroed summary, same non-consumable treatment. The identity comes
/// from [`CoreError::check_refusal`], matched structurally; this renderer
/// never inspects message text.
///
/// An `analysis_timeout` refusal consumes the stashed input-context
/// projection (#10796): the envelope then renders at the amended refusal
/// generation [`CHECK_REFUSAL_SCHEMA_VERSION`] with an `input_context` key
/// carrying the requested echo, availability-qualified resolved facts, and
/// one bounded retry. With no stashed projection the timeout refusal keeps
/// the pre-amendment `0.2` bytes, so library callers and sibling surfaces
/// see no change.
///
/// Callers try [`render_diff_scope_limited_check_json`] first, so scope-guard
/// bytes stay frozen and #4861 keeps owning those identities.
pub(crate) fn render_check_failure_json(
    input: &CheckInput,
    error: &CoreError,
) -> Result<String, String> {
    let identity = error
        .refusal_notice(&crate::config::config_error_summary)
        .identity;
    let timeout_context = (identity == "analysis_timeout")
        .then(crate::app::timeout_refusal::take_stashed)
        .flatten();
    let mut context = RefusalEnvelopeContext {
        schema_version: CHECK_OUTPUT_SCHEMA_VERSION,
        scope: "diff",
        mode: Some(input.mode.as_str()),
        root: &input.root,
        base: input.base.as_deref(),
    };
    if timeout_context.is_some() {
        context.schema_version = CHECK_REFUSAL_SCHEMA_VERSION;
    }
    let mut value = refusal_envelope_value(&context, error);
    if let Some(projection) = timeout_context {
        value["input_context"] = projection.input_context_value();
    }
    // The shared refusal block (#11584): the typed identity and message the
    // envelope already carries, plus the one stated next step (or null).
    let notice = machine_notice(error, &input.root);
    RefusalBlock::from_remedy(notice.identity, &notice.message, &notice.remedy)
        .insert_into(&mut value);
    render_pretty_with_newline(&value, "limited check")
}

/// The refusal notice every machine refusal envelope carries. A `ripr.toml`
/// that failed to load keeps its parser diagnostic redacted (config contents
/// never enter machine output), but the human stderr also names the way out
/// ("Fix the error above in ripr.toml and rerun"); without it a JSON consumer
/// had `next: null` and a message that ended at the TOML line/column (#15260).
/// The step is appended here once, with the one command that re-checks the
/// file, so the envelope's remedy and `error.next` match the human next step.
fn machine_notice(error: &CoreError, root: &std::path::Path) -> crate::core_error::RefusalNotice {
    let mut notice = error.refusal_notice(&crate::config::config_error_summary);
    if notice.identity == CONFIG_INVALID_IDENTITY
        && let Some(recovery) = crate::config::working_tree_config_recovery(&error.to_string())
    {
        // A root holding a backtick cannot round-trip through the
        // backtick-delimited prose the remedy parser reads, so the step is
        // named without the command and `next` stays null (fail closed).
        let command = config_validate_command(root);
        notice.message = if command.contains('`') {
            format!(
                "{}; {recovery}, then check it with ripr config validate --root <repository root>",
                notice.message
            )
        } else {
            format!(
                "{}; {recovery}, then check it with `{command}`",
                notice.message
            )
        };
        notice.remedy = crate::domain::RefusalRemedy::from_prose(&notice.message);
    }
    notice
}

/// `ripr config validate --root <root>` for the bound root, shell-quoted like
/// every other composed next command. A root the remedy parser cannot lift as
/// one runnable command leaves `next` null instead of naming another tree.
fn config_validate_command(root: &std::path::Path) -> String {
    let bound = crate::agent::loop_commands::bound_root(&root.to_string_lossy());
    format!(
        "ripr config validate --root {}",
        crate::agent::loop_commands::shell_arg(&bound)
    )
}

#[cfg(test)]
mod tests;
