#![forbid(unsafe_code)]
//! Repository workflow, agent and executable-file policy, independent of the RIPR product.
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
pub mod admission_incident_route;
pub mod agent_skills;
pub mod ci_scratch;
pub mod coverage_diagnostics;
pub mod doc_roles;
pub mod docs_gate;
pub mod executable_files;
pub mod focused_selection;
mod identity;
pub mod markdown_headings;
pub mod positioning_language;
pub mod product_gate_plan;
pub mod python_wheel;
pub mod qualification_scope;
pub mod repository_guard;
pub mod test_file_layout;
// Keep the shared matcher at its historical path for trusted-base compatibility.
// Its bytes are included in source_identity.rs and the build-script watch set.
#[path = "../../../xtask/src/policy/user_text.rs"]
pub mod user_text;
mod workflow_comments;
mod workflow_inventory;
pub mod workflow_lifecycle;
pub use identity::{enter_workspace_root, preflight, verify_executable_identity, verify_preflight};
pub const ROUTED_RUST_REQUIRED_RESULT_NAME: &str = "Ripr Rust Small Result";

pub fn json_summary_count(value: &Value, key: &str) -> usize {
    value
        .get("summary")
        .and_then(|summary| summary.get(key))
        .and_then(Value::as_u64)
        .and_then(|count| usize::try_from(count).ok())
        .unwrap_or(0)
}

pub fn validate_assistant_loop_health_fixture_corpus(
    violations: &mut Vec<String>,
) -> Result<(), String> {
    let base = Path::new("fixtures/boundary_gap/expected/assistant-loop-health");
    validate_assistant_loop_health_fixture_corpus_at(base, violations)
}

pub fn validate_assistant_loop_health_fixture_corpus_at(
    base: &Path,
    violations: &mut Vec<String>,
) -> Result<(), String> {
    if !base.exists() {
        violations.push(format!(
            "assistant-loop-health corpus is missing {}",
            normalize_path(base)
        ));
        return Ok(());
    }

    for required in ["README.md", "corpus.json"] {
        let path = base.join(required);
        if !path.exists() {
            violations.push(format!(
                "assistant-loop-health corpus is missing {}",
                normalize_path(&path)
            ));
        }
    }

    let corpus_path = base.join("corpus.json");
    if !corpus_path.exists() {
        return Ok(());
    }

    let corpus = match read_json_value(&corpus_path) {
        Ok(value) => value,
        Err(err) => {
            violations.push(err);
            return Ok(());
        }
    };
    if json_string_field(&corpus, "kind").as_deref() != Some("assistant_loop_health_corpus") {
        violations.push(
            "assistant-loop-health corpus kind must be assistant_loop_health_corpus".to_string(),
        );
    }
    if json_string_field(&corpus, "spec").as_deref() != Some("RIPR-SPEC-0022") {
        violations.push("assistant-loop-health corpus spec must be RIPR-SPEC-0022".to_string());
    }

    let cases = match corpus.get("cases").and_then(Value::as_array) {
        Some(cases) => cases,
        None => {
            violations.push("assistant-loop-health corpus is missing cases array".to_string());
            return Ok(());
        }
    };

    let required_cases = [
        "complete_improved",
        "partial_missing_optional",
        "missing_required_input",
        "unchanged_after_attempt",
        "regressed_after_attempt",
        "warning_heavy",
        "multi_proof",
    ];
    let mut seen_cases = BTreeSet::new();

    for case in cases {
        let case_id = json_string_field(case, "id").unwrap_or_else(|| "unknown".to_string());
        seen_cases.insert(case_id.clone());

        let expected = match case.get("expected") {
            Some(value) => value,
            None => {
                violations.push(format!(
                    "assistant-loop-health case {case_id} is missing expected"
                ));
                continue;
            }
        };
        let expected_status =
            json_string_field(expected, "status").unwrap_or_else(|| "missing".to_string());

        let report_path = match json_string_field(case, "expected_report") {
            Some(path) => path,
            None => {
                violations.push(format!(
                    "assistant-loop-health case {case_id} is missing expected_report"
                ));
                continue;
            }
        };
        let markdown_path = match json_string_field(case, "expected_markdown") {
            Some(path) => path,
            None => {
                violations.push(format!(
                    "assistant-loop-health case {case_id} is missing expected_markdown"
                ));
                continue;
            }
        };

        if let Some(proofs) = case.get("proofs").and_then(Value::as_array) {
            if proofs.is_empty() {
                violations.push(format!(
                    "assistant-loop-health case {case_id} must name at least one proof input"
                ));
            }
            for proof in proofs {
                match proof.as_str() {
                    Some(path) if Path::new(path).exists() => {}
                    Some(path) => violations.push(format!(
                        "assistant-loop-health case {case_id} proof input is missing {path}"
                    )),
                    None => violations.push(format!(
                        "assistant-loop-health case {case_id} has a non-string proof path"
                    )),
                }
            }
        } else {
            violations.push(format!(
                "assistant-loop-health case {case_id} is missing proofs array"
            ));
        }

        let report = match read_json_value(Path::new(&report_path)) {
            Ok(value) => value,
            Err(err) => {
                violations.push(format!("assistant-loop-health case {case_id}: {err}"));
                continue;
            }
        };
        if json_string_field(&report, "kind").as_deref() != Some("assistant_loop_health") {
            violations.push(format!(
                "assistant-loop-health case {case_id} report kind must be assistant_loop_health"
            ));
        }
        if json_string_field(&report, "status").as_deref() != Some(expected_status.as_str()) {
            violations.push(format!(
                "assistant-loop-health case {case_id} expected status {expected_status}"
            ));
        }
        if serde_json::to_string(&report)
            .map(|text| text.contains("\"static_class\""))
            .unwrap_or(false)
        {
            violations.push(format!(
                "assistant-loop-health case {case_id} report must use grip_class, not static_class"
            ));
        }
        validate_assistant_loop_health_count(violations, &case_id, expected, &report, "proofs");
        for key in [
            "complete",
            "partial",
            "missing_required_input",
            "missing_optional_input",
            "improved",
            "unchanged",
            "regressed",
            "unknown_movement",
            "warnings",
            "repair_queue",
        ] {
            validate_assistant_loop_health_count(violations, &case_id, expected, &report, key);
        }
        if json_usize_field(expected, "repair_queue").unwrap_or(0) > 0
            && !report
                .get("repair_queue")
                .and_then(Value::as_array)
                .is_some_and(|items| {
                    items
                        .iter()
                        .all(|item| json_string_field(item, "repair_kind").is_some())
                })
        {
            violations.push(format!(
                "assistant-loop-health case {case_id} repair_queue entries must include repair_kind"
            ));
        }
        if !report
            .get("limits")
            .and_then(Value::as_array)
            .is_some_and(|limits| {
                limits
                    .iter()
                    .any(|limit| limit.as_str() == Some("Static RIPR evidence only."))
            })
        {
            violations.push(format!(
                "assistant-loop-health case {case_id} report is missing static evidence limit"
            ));
        }

        let markdown = match fs::read_to_string(&markdown_path) {
            Ok(markdown) => markdown,
            Err(err) => {
                violations.push(format!(
                    "assistant-loop-health case {case_id} Markdown missing {}: {err}",
                    markdown_path
                ));
                continue;
            }
        };
        if !markdown.contains(&format!("Status: {expected_status}")) {
            violations.push(format!(
                "assistant-loop-health case {case_id} Markdown must pin status {expected_status}"
            ));
        }
        if json_usize_field(expected, "repair_queue").unwrap_or(0) > 0
            && ![
                "regenerate_proof",
                "regenerate_missing_artifact",
                "rerun_verify_and_receipt",
                "refresh_before_after_evidence",
                "inspect_unchanged_attempt",
                "inspect_regression",
                "inspect_summary_only_guidance",
                "attach_receipt",
                "no_repair",
            ]
            .iter()
            .any(|repair_kind| markdown.contains(repair_kind))
        {
            violations.push(format!(
                "assistant-loop-health case {case_id} Markdown repair queue must include repair_kind"
            ));
        }
    }

    for required in required_cases {
        if !seen_cases.contains(required) {
            violations.push(format!(
                "assistant-loop-health corpus is missing required case {required}"
            ));
        }
    }

    Ok(())
}

pub fn validate_assistant_loop_health_count(
    violations: &mut Vec<String>,
    case_id: &str,
    expected: &Value,
    report: &Value,
    key: &str,
) {
    let Some(expected_count) = json_usize_field(expected, key) else {
        violations.push(format!(
            "assistant-loop-health case {case_id} expected is missing {key}"
        ));
        return;
    };
    let actual_count = json_summary_count(report, key);
    if actual_count != expected_count {
        violations.push(format!(
            "assistant-loop-health case {case_id} expected {key}={expected_count}, got {actual_count}"
        ));
    }
}

pub fn finish_policy_report(
    spec: PolicyReportSpec<'_>,
    violations: &[String],
) -> Result<(), String> {
    finish_policy_report_with_disclosures(spec, violations, &[])
}

/// One advisory report section rendered regardless of pass/fail status: a
/// disclosed limitation of this run (for example the files a parser-backed
/// scan had to fall back on), never a violation.
pub struct PolicyDisclosure {
    pub heading: String,
    pub intro: String,
    pub items: Vec<String>,
}

pub fn finish_policy_report_with_disclosures(
    spec: PolicyReportSpec<'_>,
    violations: &[String],
    disclosures: &[PolicyDisclosure],
) -> Result<(), String> {
    let body = policy_report_body(&spec, violations, disclosures);
    write_report(spec.report_file, &body)?;

    if violations.is_empty() {
        println!(
            "{}: pass (target/ripr/reports/{})",
            spec.check, spec.report_file
        );
        Ok(())
    } else {
        Err(format!(
            "{} failed; see target/ripr/reports/{}\n{}",
            spec.check,
            spec.report_file,
            violations.join("\n")
        ))
    }
}

/// The full markdown body of one policy report: status, why-it-matters,
/// violations, any disclosed limitations of this run, fix guidance, and
/// the rerun command. Pure so the rendering contract stays unit-testable.
pub fn policy_report_body(
    spec: &PolicyReportSpec<'_>,
    violations: &[String],
    disclosures: &[PolicyDisclosure],
) -> String {
    let status = if violations.is_empty() {
        "pass"
    } else {
        "fail"
    };
    let mut body = format!("# {}\n\nStatus: {status}\n\n", spec.check);
    body.push_str("## Why This Matters\n\n");
    body.push_str(spec.why_it_matters);
    body.push_str("\n\n");

    if violations.is_empty() {
        body.push_str("## Violations\n\nNone detected.\n\n");
    } else {
        body.push_str("## Violations\n\n");
        for violation in violations {
            body.push_str("```text\n");
            body.push_str(violation);
            body.push_str("\n```\n\n");
        }
    }

    for disclosure in disclosures {
        body.push_str("## ");
        body.push_str(&disclosure.heading);
        body.push_str("\n\n");
        body.push_str(&disclosure.intro);
        body.push_str("\n\n");
        for item in &disclosure.items {
            body.push_str("- ");
            body.push_str(item);
            body.push('\n');
        }
        body.push('\n');
    }

    if !violations.is_empty() {
        body.push_str("## Fix Kind\n\n```text\n");
        body.push_str(fix_kind_name(&spec.fix_kind));
        body.push_str("\n```\n\n");

        body.push_str("## Recommended Fixes\n\n");
        for (index, fix) in spec.recommended_fixes.iter().enumerate() {
            body.push_str(&format!("{}. {fix}\n", index + 1));
        }
        body.push('\n');

        if let Some(template) = spec.exception_template {
            body.push_str("## Exception Template\n\n```text\n");
            body.push_str(template);
            body.push_str("\n```\n\n");
        }
    }

    body.push_str("## Rerun\n\n```bash\n");
    body.push_str(spec.rerun_command);
    body.push_str("\n```\n");
    body
}

pub fn fix_kind_name(fix_kind: &FixKind) -> &'static str {
    match fix_kind {
        FixKind::AutoFixable => "auto_fixable",
        FixKind::AuthorDecisionRequired => "author_decision_required",
        FixKind::ReviewerDecisionRequired => "reviewer_decision_required",
        FixKind::PolicyExceptionRequired => "policy_exception_required",
    }
}

fn repository_guard_violations(workflows: &[(String, String)]) -> Result<Vec<String>, String> {
    let path = Path::new(repository_guard::LEDGER);
    if !path.exists() {
        return Ok(vec![format!(
            "{} is missing; automatic workflows need a recorded repository decision",
            repository_guard::LEDGER
        )]);
    }
    let ledger = repository_guard::parse_ledger(&read_text_lossy(path)?)?;
    let settings_path = Path::new(&ledger.public_required_settings);
    let settings = if settings_path.exists() {
        Some(read_text_lossy(settings_path)?)
    } else {
        None
    };
    Ok(repository_guard::violations(
        &ledger,
        workflows,
        settings.as_deref(),
    ))
}

pub fn check_workflows_impl() -> Result<(), String> {
    let budgets = read_workflow_budgets("policy/workflow_allowlist.txt")?;
    let runtime_allowlist = read_count_allowlist("policy/workflow_action_runtime_allowlist.txt")?;
    let unpinned_allowlist = read_count_allowlist(UNPINNED_ACTION_ALLOWLIST)?;
    if !unpinned_allowlist.is_empty() {
        return Err(format!(
            "{UNPINNED_ACTION_ALLOWLIST} must remain empty after burn-down (#9529); pin third-party actions instead of restoring exceptions"
        ));
    }
    let mut violations = Vec::new();

    // Share only this invocation's YAML inputs; unbudgeted files still reach
    // scratch validation. Preflight identity reads remain independent.
    let workflows = read_workflow_sources(workflow_definition_paths()?)?;
    let actions = action_sources()?;
    let inventory = workflow_inventory::disclosure(&workflows, &actions, &mut violations)?;
    for (normalized, text) in &workflows {
        violations.extend(workflow_lifecycle::violations(normalized, text));
        let Some(budget) = budgets.get(normalized) else {
            violations.push(format!(
                "missing workflow budget for {normalized} in policy/workflow_allowlist.txt"
            ));
            continue;
        };
        violations.extend(workflow_runtime_violations(
            normalized,
            text,
            &runtime_allowlist,
        ));
        violations.extend(workflow_review_thread_mutation_violations(normalized, text));
        violations.extend(workflow_bare_self_hosted_violations(normalized, text));
        violations.extend(workflow_plain_scalar_comment_violations(normalized, text));
        violations.extend(workflow_unpinned_action_violations(
            normalized,
            text,
            &unpinned_allowlist,
        ));
        violations.extend(workflow_level_write_permission_violations(normalized, text));
        violations.extend(scratch_gc_concurrency_violations(normalized, text));
        for block in extract_workflow_run_blocks(text) {
            if block.non_empty_lines > budget.max_non_empty_lines {
                violations.push(format!(
                    "{normalized}:{} run block has {} non-empty line(s), allowed {} ({})",
                    block.line_number,
                    block.non_empty_lines,
                    budget.max_non_empty_lines,
                    budget.reason
                ));
            }
            let lower = block.text.to_ascii_lowercase();
            if lower.contains(shell_fetch_tool_name()) && lower.contains("| sh") {
                violations.push(format!(
                    "{normalized}:{} run block contains network fetch piped to sh",
                    block.line_number
                ));
            }
            if lower.contains(shell_fetch_tool_name()) && lower.contains("| bash") {
                violations.push(format!(
                    "{normalized}:{} run block contains network fetch piped to bash",
                    block.line_number
                ));
            }
        }
    }
    violations.extend(repository_guard_violations(&workflows)?);
    let workflow_paths: BTreeSet<String> = workflows.iter().map(|(path, _)| path.clone()).collect();
    violations.extend(unpinned_allowlist_missing_file_violations(
        &unpinned_allowlist,
        &workflow_paths,
    ));
    violations.extend(action_run_block_violations(&budgets, &actions));
    violations.extend(review_thread_violations_with_sources(&actions)?);
    validate_assistant_loop_health_fixture_corpus(&mut violations)?;
    if let Some(workflow) = cached_source(&workflows, ".github/workflows/routed-rust.yml")? {
        let reusable = if workflow.contains(ROUTED_RUST_REUSABLE_WORKFLOW_REF) {
            cached_source(&workflows, ROUTED_RUST_REUSABLE_WORKFLOW_PATH)?
        } else {
            None
        };
        violations.extend(routed_rust_repo_violations(workflow, reusable)?);
    }
    let action = cached_source(&actions, ci_scratch::SCRATCH_LEASE_ACTION_PATH)?;
    violations.extend(ci_scratch::scratch_lease_contract_violations(
        &workflows, action,
    ));

    finish_policy_report_with_disclosures(
        PolicyReportSpec {
            report_file: "workflows.md",
            check: "check-workflows",
            why_it_matters: "GitHub Actions should orchestrate xtask, Cargo, and npm commands instead of hiding complex shell logic in workflow YAML.",
            fix_kind: FixKind::PolicyExceptionRequired,
            recommended_fixes: &[
                "Move complex workflow logic into xtask or an npm script owned by the extension surface.",
                "Keep workflow run blocks under the documented line budget.",
                "Use Node-24-backed action majors where official releases exist.",
                "Use Node 24 for VS Code extension build and publish workflows.",
                "Add or adjust a workflow budget entry only when the workflow surface is intentionally larger.",
            ],
            rerun_command: "cargo xtask check-workflows",
            exception_template: Some(
                "policy/workflow_allowlist.txt entry:\n.github/workflows/name.yml|max_non_empty_lines|reason\n\npolicy/workflow_action_runtime_allowlist.txt entry:\n.github/workflows/name.yml|action/ref|max_count|reason",
            ),
        },
        &violations,
        &[inventory],
    )
}

/// The workflow inventory and preflight must agree on every definition path.
fn definition_paths(root: &Path, owned: impl Fn(&Path) -> bool) -> Result<Vec<PathBuf>, String> {
    let metadata = regular_metadata(root)
        .map_err(|err| format!("failed to inspect {}: {err}", root.display()))?;
    if !metadata.is_dir() {
        return Err(format!(
            "failed to inspect {}: expected a directory",
            root.display()
        ));
    }
    let mut paths = Vec::new();
    // A directory named dist or target does not make its action definition generated.
    walk_files(root, root, &mut paths, &regular_metadata, &|_| false)?;
    paths.retain(|path| owned(path));
    paths.sort();
    Ok(paths)
}

pub(crate) fn workflow_definition_paths() -> Result<Vec<PathBuf>, String> {
    definition_paths(Path::new(".github/workflows"), |path| {
        // Keep the owner's suffix match, including files named just ".yaml".
        let bytes = path.as_os_str().as_encoded_bytes();
        bytes.ends_with(b".yml") || bytes.ends_with(b".yaml")
    })
}

fn is_action_definition(path: &Path) -> bool {
    matches!(
        path.file_name().and_then(|name| name.to_str()),
        Some("action.yml" | "action.yaml")
    )
}

fn read_workflow_sources(paths: Vec<PathBuf>) -> Result<Vec<(String, String)>, String> {
    paths
        .into_iter()
        .map(|path| {
            let name = path
                .to_str()
                .ok_or_else(|| format!("workflow definition path is not UTF-8: {path:?}"))?
                .replace(std::path::MAIN_SEPARATOR, "/");
            let text = fs::read_to_string(&path)
                .map_err(|err| format!("failed to read {name} as UTF-8: {err}"))?;
            Ok((name, text))
        })
        .collect()
}

pub(crate) fn action_definition_paths() -> Result<Vec<PathBuf>, String> {
    let root = Path::new(".github/actions");
    match fs::symlink_metadata(root) {
        Ok(_) => definition_paths(root, is_action_definition),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(err) => Err(format!("failed to inspect {}: {err}", root.display())),
    }
}

fn action_sources() -> Result<Vec<(String, String)>, String> {
    read_workflow_sources(action_definition_paths()?)
}

fn cached_source<'a>(
    sources: &'a [(String, String)],
    path: &str,
) -> Result<Option<&'a str>, String> {
    if let Some((_, text)) = sources.iter().find(|(name, _)| name == path) {
        return Ok(Some(text));
    }
    // A directory in place of a named policy input is an error, just as it
    // was when the individual policy owner opened the path directly.
    if Path::new(path)
        .try_exists()
        .map_err(|err| format!("failed to inspect {path}: {err}"))?
    {
        return Err(format!(
            "failed to read {path}: expected a collected YAML file"
        ));
    }
    Ok(None)
}

/// Budget composite-action run blocks like workflow run blocks.
///
/// A local composite action is executed by the workflows that call it, so
/// shell moved into `.github/actions/*/action.yml` must not escape the
/// visible run-block budget that `policy/workflow_allowlist.txt` keeps for
/// workflow YAML (#3841 moved scratch reclamation into such an action).
pub fn composite_action_run_block_violations(
    budgets: &BTreeMap<String, WorkflowBudget>,
) -> Result<Vec<String>, String> {
    Ok(action_run_block_violations(budgets, &action_sources()?))
}

fn action_run_block_violations(
    budgets: &BTreeMap<String, WorkflowBudget>,
    actions: &[(String, String)],
) -> Vec<String> {
    let mut violations = Vec::new();
    for (normalized, text) in actions {
        let blocks = extract_workflow_run_blocks(text);
        if blocks.is_empty() {
            continue;
        }
        let Some(budget) = budgets.get(normalized) else {
            violations.push(format!(
                "missing composite action run-block budget for {normalized} in policy/workflow_allowlist.txt"
            ));
            continue;
        };
        for block in blocks {
            if block.non_empty_lines > budget.max_non_empty_lines {
                violations.push(format!(
                    "{normalized}:{} run block has {} non-empty line(s), allowed {} ({})",
                    block.line_number,
                    block.non_empty_lines,
                    budget.max_non_empty_lines,
                    budget.reason
                ));
            }
        }
    }
    violations
}

/// Keep the scratch-GC matrix isolated by pool.
///
/// A workflow-level concurrency group serializes the whole matrix behind the
/// slowest or unavailable self-hosted pool. The resulting pending-run
/// eviction is especially dangerous here because `cancelled` is not a failed
/// workflow and therefore produces no useful CI signal.
pub fn scratch_gc_concurrency_violations(path: &str, text: &str) -> Vec<String> {
    const WORKFLOW: &str = ".github/workflows/scratch-gc.yml";
    const GROUP: &str = "group: scratch-gc-${{ github.repository }}-${{ matrix.pool }}";

    if path != WORKFLOW {
        return Vec::new();
    }

    let lines: Vec<&str> = text.lines().collect();
    let has_top_level_concurrency = lines
        .iter()
        .any(|line| line.trim_start().len() == line.len() && line.trim() == "concurrency:");
    let mut in_scratch_job = false;
    let mut in_concurrency = false;
    let mut concurrency_lines = Vec::new();
    for line in &lines {
        let indent = line.len() - line.trim_start().len();
        if *line == "  scratch-gc:" {
            in_scratch_job = true;
            continue;
        }
        if in_scratch_job && indent == 2 && !line.trim().is_empty() {
            in_scratch_job = false;
            in_concurrency = false;
        }
        if in_scratch_job && indent == 4 && line.trim() == "concurrency:" {
            in_concurrency = true;
            continue;
        }
        if in_concurrency {
            if indent <= 4 && !line.trim().is_empty() {
                in_concurrency = false;
            } else {
                concurrency_lines.push(line.trim());
            }
        }
    }
    let has_pool_group = concurrency_lines.contains(&GROUP);
    let has_non_cancelling_pool_queue = concurrency_lines.contains(&"cancel-in-progress: false");

    let mut violations = Vec::new();
    if has_top_level_concurrency {
        violations.push(format!(
            "{WORKFLOW}: scratch-GC concurrency must be job-level and keyed by matrix.pool; workflow-level concurrency starves the matrix when one pool is unavailable"
        ));
    }
    if !has_pool_group || !has_non_cancelling_pool_queue {
        violations.push(format!(
            "{WORKFLOW}: scratch-GC must preserve a non-cancelling per-pool concurrency group ({GROUP})"
        ));
    }
    violations
}

/// Workflow automation must not perform review-thread resolution without adjudication.
///
/// A workflow-side review-thread mutation turns provider failure or an
/// unreviewed finding into an apparently resolved conversation. Review-thread
/// resolution remains an explicit, evidence-backed operator action; the policy
/// rejects common GraphQL/name variants so a renamed blind resolver cannot
/// re-enter unnoticed. Repository-owned delegated automation is scanned too,
/// so a local composite action or xtask helper cannot hide the mutation.
pub fn workflow_review_thread_mutation_violations(path: &str, text: &str) -> Vec<String> {
    if text_has_review_thread_mutation(text) {
        return vec![format!(
            "{path}: workflow contains a review-thread resolution mutation; review-thread resolution requires explicit adjudication outside automated workflow mutation"
        )];
    }
    Vec::new()
}

/// Scans each line and every window of up to four consecutive lines, so a
/// token split across lines (a folded YAML query, a multi-line concatenation)
/// is still found.
pub fn text_has_review_thread_mutation(text: &str) -> bool {
    scan_review_thread_windows(text, true)
}

fn scan_review_thread_windows(text: &str, join_literals: bool) -> bool {
    let lines: Vec<&str> = text.lines().collect();
    (0..lines.len()).any(|start| {
        let end = (start + 4).min(lines.len());
        (start + 1..=end).any(|stop| {
            let window = lines[start..stop].join("\n");
            review_thread_mutation_line(&window)
                || (join_literals
                    && is_graphql_call(&window)
                    && review_thread_mutation_line(&quoted_literals(&window)))
        })
    })
}

/// A split token only matters when the same window issues a GraphQL call, so
/// unrelated adjacent quoted strings (two `echo` lines) stay allowed.
fn is_graphql_call(window: &str) -> bool {
    let lowered = window.to_ascii_lowercase();
    lowered.contains("graphql") || lowered.contains("mutation")
}

/// Concatenates only the quoted string literals of `text`, so a token assigned
/// to two separate variables is joined without the variable names between its
/// halves.
fn quoted_literals(text: &str) -> String {
    let mut out = String::new();
    let mut quote: Option<char> = None;
    for character in text.chars() {
        match quote {
            Some(open) if character == open => quote = None,
            Some(_) => out.push(character),
            None if character == '\'' || character == '"' => quote = Some(character),
            None => {}
        }
    }
    out
}

pub fn review_thread_mutation_line(line: &str) -> bool {
    let normalized = line
        .chars()
        .map(|character| character.to_ascii_lowercase())
        .filter(|character| character.is_ascii_alphanumeric())
        .collect::<String>();
    normalized.contains(&review_thread_mutation_token())
}

pub fn review_thread_mutation_token() -> String {
    [
        'r', 'e', 's', 'o', 'l', 'v', 'e', 'r', 'e', 'v', 'i', 'e', 'w', 't', 'h', 'r', 'e', 'a',
        'd',
    ]
    .into_iter()
    .collect()
}

pub fn repository_owned_review_thread_mutation_violations() -> Result<Vec<String>, String> {
    review_thread_violations_with_sources(&action_sources()?)
}

fn review_thread_violations_with_sources(
    actions: &[(String, String)],
) -> Result<Vec<String>, String> {
    let mut violations = Vec::new();
    let mut check = |name: &str, text: &str| {
        if text.lines().any(review_thread_mutation_line) {
            violations.push(format!(
                "{name}: repository-owned automation contains a review-thread resolution mutation; review-thread resolution requires explicit adjudication outside automated workflow mutation"
            ));
        }
    };
    // Use the exact captured path and bytes, including names that the generic
    // collector prunes or normalizes to a different path.
    for (name, text) in actions {
        check(name, text);
    }

    for root in [
        Path::new(".github/actions"),
        Path::new(".github/scripts"),
        Path::new("scripts"),
        Path::new("tools"),
        Path::new("xtask/src"),
    ] {
        if !root.exists() {
            continue;
        }
        for path in collect_files(root)? {
            if root == Path::new(".github/actions") && is_action_definition(&path) {
                continue;
            }
            let normalized = normalize_path(&path);
            if normalized.ends_with("xtask/src/tests.rs") {
                continue;
            }
            check(&normalized, &read_text_lossy(&path)?);
        }
    }

    Ok(violations)
}

/// Flag a `run:` written as a plain YAML scalar that contains ` #`.
///
/// YAML treats ` #` in a plain scalar as the start of a comment, so the command
/// is silently truncated at that point. When the truncated remainder holds an
/// unterminated quote the shell fails with `unexpected EOF`, and when it does
/// not the step runs a *different, shorter* command with no error at all — the
/// worse outcome. A block scalar (`run: |`) has no comment rule and is immune.
///
/// This is enforced because it actually happened: a `printf` summary line
/// containing an issue reference was cut mid-string, and nothing local caught it
/// — `check-workflows` passed because it never parsed the YAML.
pub fn workflow_plain_scalar_comment_violations(path: &str, text: &str) -> Vec<String> {
    let mut violations = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let Some((_, after)) = line.split_once("run:") else {
            continue;
        };
        // Only plain scalars are affected; `run: |` and `run: >` are safe, and a
        // fully quoted scalar carries its own delimiters.
        let body = after.trim_start();
        if body.starts_with('|') || body.starts_with('>') || body.is_empty() {
            continue;
        }
        if body.starts_with('"') || body.starts_with('\'') {
            continue;
        }
        if body.contains(" #") {
            violations.push(format!(
                "{path}:{} plain-scalar `run:` contains ` #`, which YAML reads as a comment and truncates the command; use a `run: |` block scalar",
                index + 1
            ));
        }
    }
    violations
}

/// Retired exceptions to the third-party action SHA-pin rule (#9303, #9529).
pub const UNPINNED_ACTION_ALLOWLIST: &str = "policy/workflow_unpinned_action_allowlist.txt";

/// External `uses:` references in one workflow, as `(line, action@ref)`.
///
/// Every non-local action, first-party `actions/*` included, must be SHA-pinned
/// (#11692). Local `./` actions and comments are not external references.
/// A `uses:` is recognised only as a step/job key (optionally after `- `), so
/// the same text inside a `run:` string or a comment is not mistaken for one.
fn third_party_action_refs(text: &str) -> Vec<(usize, String)> {
    let mut refs = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let trimmed = line.trim_start();
        let trimmed = trimmed.strip_prefix("- ").unwrap_or(trimmed).trim_start();
        let Some(value) = trimmed.strip_prefix("uses:") else {
            continue;
        };
        let value = value.split(" #").next().unwrap_or("").trim();
        let value = value.trim_matches(|c| c == '"' || c == '\'');
        if value.is_empty() || value.starts_with("./") {
            continue;
        }
        refs.push((index + 1, value.to_string()));
    }
    refs
}

fn is_full_commit_sha(reference: &str) -> bool {
    reference.len() == 40
        && reference
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Fail an external action (or reusable workflow) that is not pinned to a
/// full 40-hex commit SHA.
///
/// A tag or branch is mutable: whoever controls it can change the code that
/// runs beside this job's `GITHUB_TOKEN` and secrets. First-party `actions/*`
/// are pinned too (#11692); `deprecated_workflow_action_refs` rejects retired
/// majors both as tags and as a SHA pin whose version comment names them. Existing
/// exceptions were held in `policy/workflow_unpinned_action_allowlist.txt` with
/// a per-file count. The production entry point now requires that retired
/// allowlist to remain empty, including rows whose count is zero (#9529).
pub fn workflow_unpinned_action_violations(
    path: &str,
    text: &str,
    allowlist: &BTreeMap<(String, String), usize>,
) -> Vec<String> {
    let mut violations = Vec::new();
    let mut found: BTreeMap<String, usize> = BTreeMap::new();
    for (line_number, reference) in third_party_action_refs(text) {
        let pinned = reference
            .rsplit_once('@')
            .is_some_and(|(_, tail)| is_full_commit_sha(tail));
        if pinned {
            continue;
        }
        *found.entry(reference.clone()).or_default() += 1;
        if !allowlist.contains_key(&(path.to_string(), reference.clone())) {
            violations.push(format!(
                "{path}:{line_number} third-party action `{reference}` is not pinned to a full commit SHA; pin `owner/repo@<40-hex> # <ref>` (resolve the ref to its commit); {UNPINNED_ACTION_ALLOWLIST} must remain empty"
            ));
        }
    }
    for ((allowed_path, reference), allowed) in allowlist {
        if allowed_path != path {
            continue;
        }
        let count = found.get(reference).copied().unwrap_or(0);
        if count > *allowed {
            violations.push(format!(
                "{path} uses unpinned `{reference}` {count} time(s), allowed {allowed} in {UNPINNED_ACTION_ALLOWLIST}"
            ));
        } else if count < *allowed {
            violations.push(format!(
                "{UNPINNED_ACTION_ALLOWLIST} allows `{reference}` {allowed} time(s) in {path} but only {count} remain; lower or remove the row"
            ));
        }
    }
    violations
}

/// Drop a YAML trailing comment: ` #` or a tab-then-`#` starts one.
fn strip_yaml_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    for (index, byte) in bytes.iter().enumerate() {
        if *byte == b'#' && (index == 0 || matches!(bytes[index - 1], b' ' | b'\t')) {
            return &line[..index];
        }
    }
    line
}

fn yaml_scalar(value: &str) -> &str {
    value.trim().trim_matches(|c| c == '"' || c == '\'')
}

/// Fail a workflow whose top-level `permissions:` grants `contents: write`
/// (block or flow style) or `write-all`.
///
/// A workflow-wide write token reaches every job, including secret-holding
/// ones (#9303). Grant write at job level, on the job that needs it.
pub fn workflow_level_write_permission_violations(path: &str, text: &str) -> Vec<String> {
    let mut violations = Vec::new();
    // The document's top level is the indent of its first real key, so a
    // uniformly indented file cannot hide a workflow-level `permissions:`.
    let base = text
        .lines()
        .map(strip_yaml_comment)
        .find(|line| !line.trim().is_empty())
        .map_or(0, |line| line.len() - line.trim_start().len());
    let mut in_block = false;
    for (index, raw) in text.lines().enumerate() {
        let line_number = index + 1;
        let line = strip_yaml_comment(raw).trim_end();
        if line.trim().is_empty() {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        if indent == base
            && let Some(value) = line.trim_start().strip_prefix("permissions:")
        {
            in_block = true;
            let value = yaml_scalar(value);
            if value == "write-all" {
                violations.push(format!(
                    "{path}:{line_number} workflow-level `permissions: write-all`; grant scopes per job"
                ));
            }
            if let Some(flow) = value.strip_prefix('{') {
                let flow = flow.trim_end_matches('}');
                let grants_write = flow.split(',').any(|entry| {
                    entry.split_once(':').is_some_and(|(key, v)| {
                        yaml_scalar(key) == "contents" && yaml_scalar(v) == "write"
                    })
                });
                if grants_write {
                    violations.push(format!(
                        "{path}:{line_number} workflow-level `contents: write` reaches every job; declare it on the job that needs it"
                    ));
                }
            }
            continue;
        }
        if !in_block {
            continue;
        }
        if indent <= base {
            in_block = false;
            continue;
        }
        if let Some((key, value)) = line.trim().split_once(':')
            && yaml_scalar(key) == "contents"
            && yaml_scalar(value) == "write"
        {
            violations.push(format!(
                "{path}:{line_number} workflow-level `contents: write` reaches every job; declare it on the job that needs it"
            ));
        }
    }
    violations
}

/// Allowlist rows naming a workflow file that no longer exists would silently
/// keep their exception; the per-file ratchet never sees them.
pub fn unpinned_allowlist_missing_file_violations(
    allowlist: &BTreeMap<(String, String), usize>,
    existing_paths: &BTreeSet<String>,
) -> Vec<String> {
    allowlist
        .keys()
        .filter(|(path, _)| !existing_paths.contains(path))
        .map(|(path, reference)| {
            format!(
                "{UNPINNED_ACTION_ALLOWLIST} has a row for `{reference}` in {path}, which is not a checked-in workflow; remove the row"
            )
        })
        .collect()
}

pub fn workflow_bare_self_hosted_violations(path: &str, text: &str) -> Vec<String> {
    let mut violations = Vec::new();
    let lines: Vec<&str> = text.lines().collect();
    for (index, line) in lines.iter().enumerate() {
        let lower = line.to_ascii_lowercase();
        if lower.contains("runs-on:")
            && lower.contains('[')
            && lower.contains("self-hosted")
            && lower.contains("linux")
            && lower.contains("x64")
        {
            violations.push(format!(
                "{path}:{} bare inline self-hosted/linux/x64 runs-on is forbidden; use explicit group and capacity labels",
                index + 1
            ));
        }

        if line.trim() != "- self-hosted" {
            continue;
        }
        let end = (index + 17).min(lines.len());
        let start = index.saturating_sub(8);
        let window = &lines[start..end];
        let has_linux = window.iter().any(|candidate| candidate.trim() == "- linux");
        let has_x64 = window.iter().any(|candidate| candidate.trim() == "- x64");
        let has_group = window
            .iter()
            .any(|candidate| candidate.trim_start().starts_with("group: em-ci-"));
        let has_capacity = window.iter().any(|candidate| {
            matches!(
                candidate.trim(),
                "- em-ci"
                    | "- ci-nano"
                    | "- policy-nano"
                    | "- workflow-nano"
                    | "- rust-tiny"
                    | "- rust-medium"
                    | "- rust-large"
                    | "- rust-16gb"
                    | "- cx23"
                    | "- cx33"
                    | "- cx43"
                    | "- cx53"
                    | "- cpx42"
            )
        });
        if has_linux && has_x64 && !(has_group && has_capacity) {
            violations.push(format!(
                "{path}:{} bare self-hosted block lacks group/capacity labels",
                index + 1
            ));
        }
    }
    violations
}

pub fn routed_rust_workflow_contract_violations_for_repo() -> Result<Vec<String>, String> {
    let workflow_path = Path::new(".github/workflows/routed-rust.yml");
    if !workflow_path.exists() {
        return Ok(Vec::new());
    }

    let workflow = read_text_lossy(workflow_path)?;
    let reusable_workflow = if workflow.contains(ROUTED_RUST_REUSABLE_WORKFLOW_REF) {
        optional_policy_text(ROUTED_RUST_REUSABLE_WORKFLOW_PATH)?
    } else {
        None
    };
    routed_rust_repo_violations(&workflow, reusable_workflow.as_deref())
}

fn routed_rust_repo_violations(
    workflow: &str,
    reusable_workflow: Option<&str>,
) -> Result<Vec<String>, String> {
    let settings = optional_policy_text(".github/settings.yml")?;
    let lane_whitelist = optional_policy_text("policy/ci-lane-whitelist.toml")?;

    Ok(routed_rust_workflow_contract_violations_with_reusable(
        workflow,
        reusable_workflow,
        settings.as_deref(),
        lane_whitelist.as_deref(),
    ))
}

pub fn optional_policy_text(path: &str) -> Result<Option<String>, String> {
    let path = Path::new(path);
    if path.exists() {
        read_text_lossy(path).map(Some)
    } else {
        Ok(None)
    }
}

/// Routed-rust jobs that must each carry an explicit `timeout-minutes`
/// deadline (issue #2230).
pub const ROUTED_RUST_DEADLINE_JOBS: [&str; 4] =
    ["detect-docs-only", "rust-github", "docs-gate", "result"];

pub const ROUTED_RUST_IMPLEMENTATION_JOBS: [&str; 1] = ["rust-github"];

/// Jobs of the reusable workflow that run proof, each with its report upload
/// step. Each must carry the runner and artifact contracts itself: a whole-file
/// search would let one job's or step's copy cover another's (#20606).
pub const RUST_GATES_PROOF_JOBS: [(&str, &str); 2] = [
    ("rust-gates", "Upload RIPR reports"),
    ("pr-evidence", "Upload PR evidence"),
];

pub const ROUTED_RUST_REUSABLE_WORKFLOW_PATH: &str = ".github/workflows/rust-gates.yml";

pub const ROUTED_RUST_REUSABLE_WORKFLOW_REF: &str = "uses: ./.github/workflows/rust-gates.yml";

/// Whether any line in the named job block satisfies `predicate`.
/// Job keys are exactly two-space-indented `name:` lines under `jobs:`;
/// anything deeper belongs to the current block.
pub fn routed_rust_job_block_any(
    workflow: &str,
    job: &str,
    mut predicate: impl FnMut(&str) -> bool,
) -> bool {
    let job_header = format!("{job}:");
    let mut in_block = false;
    for line in workflow.lines() {
        // Comments are not workflow structure: a guard word in a `#` line must
        // neither satisfy a predicate nor open or close a job block.
        if line.trim_start().starts_with('#') {
            continue;
        }
        let job_level_key = line.starts_with("  ")
            && !line.starts_with("   ")
            && line.trim_end().ends_with(':')
            && !line.trim_start().starts_with('-');
        if job_level_key {
            in_block = line.trim() == job_header;
            continue;
        }
        if in_block && !line.is_empty() && !line.starts_with(' ') {
            break;
        }
        if in_block && predicate(line) {
            return true;
        }
    }
    false
}

pub fn routed_rust_job_block_has_deadline(workflow: &str, job: &str) -> bool {
    routed_rust_job_block_any(workflow, job, |line| {
        !line.trim_start().starts_with('#') && line.contains("timeout-minutes:")
    })
}

pub fn routed_rust_job_uses_reusable_workflow(workflow: &str, job: &str) -> bool {
    routed_rust_job_block_any(workflow, job, |line| {
        line.strip_prefix("    ") == Some(ROUTED_RUST_REUSABLE_WORKFLOW_REF)
    })
}

pub fn routed_rust_job_block_has_with_value(workflow: &str, job: &str, value: &str) -> bool {
    let mut in_with = false;
    routed_rust_job_block_any(workflow, job, |line| {
        if line == "    with:" {
            in_with = true;
            return false;
        }
        if in_with && line.starts_with("    ") && !line.starts_with("     ") {
            in_with = false;
        }
        in_with && line.strip_prefix("      ") == Some(value)
    })
}

pub fn reusable_workflow_jobs(workflow: &str) -> Vec<String> {
    let mut jobs = Vec::new();
    let mut in_jobs = false;
    for line in workflow.lines() {
        if line.trim_end() == "jobs:" {
            in_jobs = true;
            continue;
        }
        if in_jobs && !line.is_empty() && !line.starts_with(' ') {
            break;
        }
        if in_jobs
            && line.starts_with("  ")
            && !line.starts_with("   ")
            && line.trim_end().ends_with(':')
            && !line.trim_start().starts_with('-')
        {
            jobs.push(line.trim().trim_end_matches(':').to_string());
        }
    }
    jobs
}

pub fn routed_rust_workflow_contract_violations(
    workflow: &str,
    settings: Option<&str>,
    lane_whitelist: Option<&str>,
) -> Vec<String> {
    routed_rust_workflow_contract_violations_with_reusable(workflow, None, settings, lane_whitelist)
}

/// How Routed Rust Small treats one GitHub event after reading the workflow YAML.
///
/// The workflow file is the authority. This classifier inspects `on.pull_request.types`
/// so a re-added Draft or label event cannot be hidden behind a hardcoded
/// desired policy (#4380, #4986).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoutedRustEventRoute {
    LaunchFullGate,
    /// A non-request label event: the workflow runs but allocates no work and
    /// posts only `Merge-ready Nonrequest`, never the required context.
    NonrequestLabel,
    WorkflowNotTriggered,
}

pub const ROUTED_RUST_READY_EVENT: &str = "labeled";

/// The merge-queue activity type that requests the same qualification once per
/// queue entry (#4986). It coexists with the label request while the
/// repository cuts over to the merge queue.
pub const ROUTED_RUST_QUEUE_EVENT: &str = "checks_requested";

/// The queue-entry resolver must read the PR out of the merge-group ref.
pub const ROUTED_RUST_QUEUE_ENTRY_SNIPPET: &str =
    "GROUP_HEAD_REF: ${{ github.event.merge_group.head_ref }}";

/// The only label whose event requests the protected qualification (#4986).
pub const ROUTED_RUST_REQUEST_LABEL: &str = "merge-ready";

/// Result job name for every pull_request label event that is not a request.
pub const ROUTED_RUST_NONREQUEST_RESULT_NAME: &str = "Merge-ready Nonrequest";

/// The result job name expression: the required context only for queue/manual
/// runs and an explicit merge-ready request, a different name otherwise.
pub const ROUTED_RUST_RESULT_NAME_EXPRESSION: &str = "name: ${{ (github.event_name != 'pull_request' || github.event.label.name == 'merge-ready') && 'Ripr Rust Small Result' || 'Merge-ready Nonrequest' }}";

/// Job-level request guard that withholds docs detection and admission
/// (and therefore every implementation job) from nonrequest label events.
pub const ROUTED_RUST_REQUEST_GUARD_SNIPPET: &str =
    "github.event_name != 'pull_request' || github.event.label.name == 'merge-ready'";

pub const ROUTED_RUST_CONCURRENCY_GROUP_SNIPPET: &str = "group: ${{ github.event_name == 'pull_request' && github.event.label.name != 'merge-ready' && format('{0}-{1}-nonrequest-{2}', github.workflow, github.event.pull_request.number, github.run_id) || format('{0}-{1}-{2}', github.workflow, github.event.pull_request.number || github.ref, github.event_name) }}";

pub const ROUTED_RUST_READY_CANCEL_SNIPPET: &str =
    "cancel-in-progress: ${{ github.event_name == 'pull_request' }}";

pub const ROUTED_RUST_IGNORED_LABEL_RESULT_NAME: &str = "Ripr Rust Small Ignored Label Event";

pub const ROUTED_RUST_DRAFT_GUARD_SNIPPET: &str = "github.event.pull_request.draft";

pub fn routed_rust_pull_request_types(workflow: &str) -> Option<Vec<String>> {
    routed_rust_event_types(workflow, "pull_request")
}

pub fn routed_rust_event_types(workflow: &str, event: &str) -> Option<Vec<String>> {
    // Parse the repository's static inline on.pull_request.types declaration.
    // A commented declaration, dispatch input, or job's block-scalar text must
    // not impersonate event admission. Unsupported layouts return None so the
    // policy caller can reject unauditable declarations.
    let mut in_events = false;
    let mut in_pull_request = false;
    let header = format!("  {event}:");
    for raw in workflow.lines() {
        let line = raw.split(" #").next()?.trim_end();
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        if line == "on:" {
            in_events = true;
            continue;
        }
        if !in_events {
            continue;
        }
        if !line.starts_with(' ') {
            break;
        }
        if line.starts_with("  ") && !line.starts_with("   ") {
            in_pull_request = line == header;
            continue;
        }
        if in_pull_request && let Some(types) = line.strip_prefix("    types:") {
            let items = types.trim().strip_prefix('[')?.strip_suffix(']')?;
            if items.trim().is_empty() {
                return Some(Vec::new());
            }
            return items
                .split(',')
                .map(|item| {
                    let value = item.trim();
                    let value = if let Some(quoted) = value.strip_prefix('\'') {
                        quoted.strip_suffix('\'')?
                    } else if let Some(quoted) = value.strip_prefix('"') {
                        quoted.strip_suffix('"')?
                    } else {
                        value
                    };
                    (!value.is_empty()
                        && value.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
                    .then(|| value.to_owned())
                })
                .collect();
        }
    }
    None
}

pub fn routed_rust_event_route(
    workflow: &str,
    event_name: &str,
    action: Option<&str>,
    label: Option<&str>,
) -> RoutedRustEventRoute {
    if !routed_rust_event_subscribed(workflow, event_name) {
        return RoutedRustEventRoute::WorkflowNotTriggered;
    }
    if event_name == "merge_group" {
        let action = action.unwrap_or("");
        if !routed_rust_event_types(workflow, "merge_group")
            .is_some_and(|types| types.iter().any(|value| value == action))
        {
            return RoutedRustEventRoute::WorkflowNotTriggered;
        }
    }
    if event_name == "pull_request" {
        let action = action.unwrap_or("");
        if let Some(types) = routed_rust_pull_request_types(workflow)
            && !types.iter().any(|value| value == action)
        {
            return RoutedRustEventRoute::WorkflowNotTriggered;
        }
        if action == "labeled"
            && !label.is_some_and(|value| value.eq_ignore_ascii_case(ROUTED_RUST_REQUEST_LABEL))
        {
            return RoutedRustEventRoute::NonrequestLabel;
        }
    }
    RoutedRustEventRoute::LaunchFullGate
}

fn routed_rust_event_subscribed(workflow: &str, event: &str) -> bool {
    // Reuse the lifecycle owner's parser. Unknown syntax cannot establish that
    // a workflow will stay quiet; the policy validator separately refuses it.
    workflow_lifecycle::event_declarations(workflow)
        .map_or(true, |events| events.contains_key(event))
}

/// Enforce the merge-ready request law declared by
/// `.github/workflows/routed-rust.yml` (#4986, #8082).
///
/// An explicit `merge-ready` label event is the sole pull-request qualification
/// request. A skipped required job reports success, so this validator fails
/// closed on every path that could let another event produce the protected
/// required context: only `labeled` is subscribed, the result job name is an
/// expression yielding the required name solely for a merge-ready request (or
/// queue/manual runs), docs detection and admission are withheld from
/// other labels, and the result job always runs so a nonrequest exists only
/// under a different name.
pub fn routed_rust_ready_event_contract_violations(workflow: &str) -> Vec<String> {
    let mut violations = Vec::new();
    if routed_rust_event_subscribed(workflow, "push") {
        violations.push(
            ".github/workflows/routed-rust.yml must not replay ordinary main-push qualification (#14500, #7827)".to_string(),
        );
    }
    match routed_rust_event_types(workflow, "merge_group") {
        None => violations.push(
            ".github/workflows/routed-rust.yml must declare an inline merge_group types array so the merge-queue admission contract is auditable (#4986)".to_string(),
        ),
        Some(types) if types != [ROUTED_RUST_QUEUE_EVENT] => violations.push(format!(
            ".github/workflows/routed-rust.yml merge_group types must be exactly `[{ROUTED_RUST_QUEUE_EVENT}]`; found {types:?} (#4986)"
        )),
        Some(_) => {}
    }
    if !workflow.contains(ROUTED_RUST_QUEUE_ENTRY_SNIPPET) {
        violations.push(format!(
            ".github/workflows/routed-rust.yml admission must resolve the queued PR from the merge-group ref (`{ROUTED_RUST_QUEUE_ENTRY_SNIPPET}`) so claim and scope admission (#8192) still bind the merged candidate"
        ));
    }
    let has_pull_request_trigger = workflow
        .lines()
        .map(str::trim)
        .any(|line| line == "pull_request:");
    if !has_pull_request_trigger {
        return violations;
    }
    let Some(types) = routed_rust_pull_request_types(workflow) else {
        violations.push(
            ".github/workflows/routed-rust.yml must declare an inline pull_request types array so the Ready-only admission contract is auditable (#4986)".to_string(),
        );
        return violations;
    };
    for (label, snippet) in [
        (
            "forward the queued PR's labels to the gate",
            "pr-labels: ${{ needs.admission.outputs.labels }}",
        ),
        (
            "retain same-repository head and base requirements in live eligibility",
            ".head.repo.full_name == $repo and\n                .base.ref == \"main\" and .base.repo.full_name == $repo and",
        ),
        (
            "bind every constituent commit in a merge group to a single-parent linear chain",
            "[ -n \"${p1:-}\" ] && [ -z \"${p2_extra:-}\" ] && [ \"$p1\" = \"$expected_parent\" ]",
        ),
        (
            "preserve the queue ref PR capture before the SHA format checks",
            "ref_pr=\"${BASH_REMATCH[1]}\" ref_sha=\"${BASH_REMATCH[2]}\"\n            [[ \"$GROUP_BASE_SHA\"",
        ),
        (
            "bind every inline constituent admission to its repository and PR number",
            "ADMISSION_REPOSITORY=\"$REPOSITORY\" ADMISSION_PR_NUMBER=\"$c_pr\" python3",
        ),
        (
            "classify every merge-group constituent from its own changed paths",
            "if classify_constituent_docs \"$c_files\"",
        ),
        (
            "keep agent-contract markdown on the full-proof lane for merge-group constituents",
            ".agents/skills/*|.claude/skills/*|docs/agent-context/*) return 1 ;;",
        ),
        (
            "admit the merge-group tip with its own docs-only classification",
            "docs-only: ${{ steps.entry.outputs.tip_docs_only || needs.detect-docs-only.outputs.docs_only || 'false' }}",
        ),
        (
            "admit additional merge-group constituents with their own docs-only classifications",
            "while IFS=$'\\t' read -r c_pr c_head c_docs_only; do",
        ),
        (
            "use the local hard-cut template only on a verified 404",
            "elif grep -q 'HTTP 404' \"$packet_err\"; then",
        ),
        (
            "refuse non-404 generated-path declaration read failures",
            "elif ! grep -q 'HTTP 404' \"$packet_err\"; then",
        ),
        (
            "bind the queue ref sha to the live head or group base",
            "[ \"$ref_sha\" = \"$head\" ] || [ \"$ref_sha\" = \"$GROUP_BASE_SHA\" ]",
        ),
        (
            "require the PR ref to still name the live head before binding the queued commit",
            "[ \"$fetched\" = \"$c_head\" ]",
        ),
        (
            "bind the queued commit's tree to the live head merged onto the group base",
            "[ \"${merged%%$'\\n'*}\" = \"$(git rev-parse \"${c_sha}^{tree}\")\" ]",
        ),
        (
            "consume the same-head succession read as the last live eligibility check",
            "            read_succession\n          }\n",
        ),
        (
            "refuse an older run or a newer attempt of the same head and request",
            ".id != $id and .run_number >= $number)] | length) == 0",
        ),
        (
            "bind the succession read to this run's own attempt",
            ".id == $id and .run_attempt == $attempt and .head_sha == $head",
        ),
        (
            "run the extension e2e as a job of this run through the reusable workflow, so no other request's result can be read (#12252)",
            "  vscode-e2e:\n    name: vscode extension e2e\n    needs: [vscode-select, admission]\n",
        ),
        (
            "select the extension e2e from the admitted diff and the full-ci and vscode labels (#12252)",
            "case \",$LABELS,\" in *,full-ci,*|*,vscode,*) return 0 ;; esac",
        ),
        (
            "run the extension e2e only when selected, by calling the reusable workflow (#12252)",
            "    if: github.repository == 'EffortlessMetrics/ripr-swarm' && (!cancelled() && needs.admission.result == 'success' && needs.admission.outputs.proof_phase == 'qualification' && (github.event_name != 'merge_group' || needs.admission.outputs.request == format('{0}-{1}', github.run_id, github.run_attempt)) && needs.vscode-select.result == 'success' && needs.vscode-select.outputs.selected == 'true')\n    uses: ./.github/workflows/vscode-e2e.yml\n",
        ),
        (
            "read this run's own selection and e2e results in the Result (#12252)",
            "          SELECT_RESULT: ${{ needs.vscode-select.result }}\n          SELECTED: ${{ needs.vscode-select.outputs.selected }}\n          E2E_RESULT: ${{ needs.vscode-e2e.result }}\n",
        ),
        (
            "classify the admitted head and labels in the extension selection (#12252)",
            "          HEAD_SHA: ${{ needs.admission.outputs.head }}\n          LABELS: ${{ needs.admission.outputs.labels }}\n",
        ),
        (
            "make the Result depend on the extension selection and e2e jobs (#12252)",
            "docs-gate, vscode-select, vscode-e2e]",
        ),
        (
            "require the extension e2e result for the admitted head before summarizing (#12122)",
            "      - name: Require the extension e2e result for the admitted head\n        id: vscode\n",
        ),
        (
            "pass a selected extension e2e only when it succeeded (#12252)",
            "true:success)",
        ),
        (
            "pass an unselected extension e2e only when it was skipped (#12252)",
            "false:skipped)",
        ),
        (
            "fail the Result when the selected extension e2e did not succeed (#12122)",
            "[ \"$VSCODE_CHECK_RESULT\" != success ]",
        ),
    ] {
        if !workflow.contains(snippet) {
            violations.push(format!(
                ".github/workflows/routed-rust.yml must {label} (`{snippet}`) (#4986)"
            ));
        }
    }
    let ready_only = [ROUTED_RUST_READY_EVENT];
    let unexpected: Vec<&str> = types
        .iter()
        .map(String::as_str)
        .filter(|value| !ready_only.contains(value))
        .collect();
    if !unexpected.is_empty() || types.len() != ready_only.len() {
        violations.push(format!(
            ".github/workflows/routed-rust.yml pull_request types must be exactly `[{ROUTED_RUST_READY_EVENT}]`; unexpected activity types: {unexpected:?}. The `{ROUTED_RUST_REQUEST_LABEL}` label event is the sole pull-request qualification request and every other pull_request activity type must stay withheld (#4986)"
        ));
    }
    if !workflow.contains(ROUTED_RUST_CONCURRENCY_GROUP_SNIPPET) {
        violations.push(
            ".github/workflows/routed-rust.yml must keep the event-qualified concurrency group with a unique per-run nonrequest group so push and manual work cannot replace each other and an ordinary label cannot cancel a merge-ready qualification (#4986)".to_string(),
        );
    }
    if !workflow.contains(ROUTED_RUST_READY_CANCEL_SNIPPET) {
        violations.push(
            ".github/workflows/routed-rust.yml must keep `cancel-in-progress: ${{ github.event_name == 'pull_request' }}` so a repeated merge-ready request replaces the prior admission attempt without cancelling push or manual runs (#4986)".to_string(),
        );
    }
    for job in ROUTED_RUST_IMPLEMENTATION_JOBS {
        let mut in_job_condition = false;
        if routed_rust_job_block_any(workflow, job, |line| {
            // Only the job's own `if:` (and its folded continuation lines)
            // decides cancellation; step-level `if: always()` cleanup is fine.
            if line.starts_with("    ") && !line.starts_with("     ") {
                in_job_condition = line.trim_start().starts_with("if:");
            } else if !line.starts_with("      ") && !line.trim().is_empty() {
                in_job_condition = false;
            }
            let normalized: String = line
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect::<String>()
                .to_ascii_lowercase();
            in_job_condition && normalized.contains("always()")
        }) {
            violations.push(format!(
                ".github/workflows/routed-rust.yml implementation job `{job}` must not use `always()` in its job condition; a job-level `always()` survives cancellation, so a repeated merge-ready request queues behind the obsolete head's full gate. Use `!cancelled()` (#6729)"
            ));
        }
    }
    if workflow.contains(ROUTED_RUST_DRAFT_GUARD_SNIPPET) {
        violations.push(
            ".github/workflows/routed-rust.yml must not gate jobs on `github.event.pull_request.draft`; a skipped required job reports success, so job guards cannot distinguish withheld context from proof (#4986)".to_string(),
        );
    }
    if workflow.contains(ROUTED_RUST_IGNORED_LABEL_RESULT_NAME) {
        violations.push(
            ".github/workflows/routed-rust.yml must not post the retired `Ripr Rust Small Ignored Label Event` pseudo-result; the required context is either earned by a merge-ready request run or absent (#4986)".to_string(),
        );
    }
    // The result job must run for every event (never skipped, a skipped
    // required job reports success) and carry the single name expression.
    if !routed_rust_job_block_any(workflow, "result", |line| {
        line.trim() == ROUTED_RUST_RESULT_NAME_EXPRESSION
    }) {
        violations.push(format!(
            ".github/workflows/routed-rust.yml result job must be named by exactly `{ROUTED_RUST_RESULT_NAME_EXPRESSION}` so `{ROUTED_RUST_REQUIRED_RESULT_NAME}` is posted only for queue/manual runs and a `{ROUTED_RUST_REQUEST_LABEL}` request and every other label event posts `{ROUTED_RUST_NONREQUEST_RESULT_NAME}` (#4986)"
        ));
    }
    if !routed_rust_job_block_any(workflow, "result", |line| {
        line.trim_end()
            == "    if: github.repository == 'EffortlessMetrics/ripr-swarm' && (always())"
    }) {
        violations.push(
            ".github/workflows/routed-rust.yml result job must keep the job-level `if: github.repository == 'EffortlessMetrics/ripr-swarm' && (always())` so the required context is reported (failed) rather than skipped in ripr-swarm when a prerequisite is skipped or cancelled; the repository guard keeps it out of public ripr (#4986, policy/repository-guard.toml)".to_string(),
        );
    }
    for job in ["detect-docs-only", "admission"] {
        if !routed_rust_job_block_any(workflow, job, |line| {
            line.contains(ROUTED_RUST_REQUEST_GUARD_SNIPPET)
        }) {
            violations.push(format!(
                ".github/workflows/routed-rust.yml job `{job}` must carry the request guard `{ROUTED_RUST_REQUEST_GUARD_SNIPPET}` so a nonrequest label event allocates no qualification work (#4986)"
            ));
        }
    }
    // A refused merge-ready request loses its label so it cannot keep
    // re-requesting qualification (#19868). The hygiene job is scoped to the
    // admission job's failure on a same-repository merge-ready request, may
    // only delete that one label, and dedupes its refusal comment by marker.
    for (label, snippet) in [
        (
            "depend only on admission for refusal hygiene",
            "needs: [admission]",
        ),
        (
            "run refusal hygiene only on an admission failure",
            "needs.admission.result == 'failure'",
        ),
        (
            "run refusal hygiene only for the merge-ready label",
            "github.event.label.name == 'merge-ready'",
        ),
        (
            "delete only the merge-ready label after a refusal",
            "gh api --method DELETE \"repos/$REPOSITORY/issues/$PR_NUMBER/labels/merge-ready\"",
        ),
        (
            "dedupe refusal comments by the admission-refusal marker",
            "admission-refusal:$PR_HEAD:$digest",
        ),
        (
            "act only while the refused head is still the live head",
            "\"$live_head\" != \"$PR_HEAD\"",
        ),
    ] {
        if !routed_rust_job_block_any(workflow, "admission-refusal-hygiene", |line| {
            line.contains(snippet)
        }) {
            violations.push(format!(
                ".github/workflows/routed-rust.yml admission-refusal-hygiene job must {label} (`{snippet}`) (#19868)"
            ));
        }
    }
    violations
}

pub fn routed_rust_workflow_contract_violations_with_reusable(
    workflow: &str,
    reusable_workflow: Option<&str>,
    settings: Option<&str>,
    lane_whitelist: Option<&str>,
) -> Vec<String> {
    let mut violations = Vec::new();
    let delegated_jobs: Vec<&str> = ROUTED_RUST_IMPLEMENTATION_JOBS
        .iter()
        .copied()
        .filter(|job| routed_rust_job_uses_reusable_workflow(workflow, job))
        .collect();
    let delegated = !delegated_jobs.is_empty();

    if !delegated {
        violations.push(format!(
            ".github/workflows/routed-rust.yml must delegate the hosted implementation job to `{ROUTED_RUST_REUSABLE_WORKFLOW_PATH}`"
        ));
    }

    let implementation_workflow = if delegated {
        match reusable_workflow {
            Some(reusable) => reusable,
            None => {
                violations.push(format!(
                    ".github/workflows/routed-rust.yml delegates implementation jobs to missing `{ROUTED_RUST_REUSABLE_WORKFLOW_PATH}`"
                ));
                ""
            }
        }
    } else {
        workflow
    };
    let implementation_copies = 1;
    for (label, snippet) in [
        ("normalized result job", "Ripr Rust Small Result"),
        (
            "normalized docs detection failure",
            "docs-surface detection result was $DOCS_DETECT_RESULT",
        ),
    ] {
        if !workflow.contains(snippet) {
            violations.push(format!(
                ".github/workflows/routed-rust.yml is missing {label}: `{snippet}`"
            ));
        }
    }

    // #14200: the required route has no dependency on runner inventory or a
    // private host. Keep this separate from rust-gates' manual scratch support.
    let retirement_source = workflow_comments::without_comments(workflow);
    for retired in [
        "  route:",
        "EM_RUNNER_READ_TOKEN",
        "/actions/runners",
        "needs.route",
        "rust-cx43",
        "rust-cpx42",
        "rust-cx53",
        "self-hosted",
    ] {
        if retirement_source.contains(retired) {
            violations.push(format!(
                ".github/workflows/routed-rust.yml must retire runner inventory and private-host routing: `{retired}`"
            ));
        }
    }
    let hosted_guard = "!cancelled() && needs.admission.result == 'success' && needs.admission.outputs.proof_phase == 'qualification' && (github.event_name != 'merge_group' || needs.admission.outputs.request == format('{0}-{1}', github.run_id, github.run_attempt)) && needs.detect-docs-only.result == 'success' && needs.admission.outputs.docs_only != 'true'";
    for job in ["rust-github", "rust-github-tests"] {
        let mut condition = String::new();
        let mut in_condition = false;
        routed_rust_job_block_any(workflow, job, |line| {
            if let Some(value) = line.strip_prefix("    if: ") {
                if !condition.is_empty() {
                    condition.push_str(" duplicate condition ");
                }
                in_condition = value == ">-";
                if !in_condition {
                    condition.push_str(value);
                }
            } else if in_condition {
                if let Some(value) = line.strip_prefix("      ") {
                    if !condition.is_empty() {
                        condition.push(' ');
                    }
                    condition.push_str(value.trim());
                } else if !line.trim().is_empty() {
                    in_condition = false;
                }
            }
            false
        });
        if condition
            != format!("github.repository == 'EffortlessMetrics/ripr-swarm' && ( {hosted_guard} )")
        {
            violations.push(format!(
                ".github/workflows/routed-rust.yml hosted job `{job}` must keep the admission, docs and cancellation guard `{hosted_guard}` inside the ripr-swarm repository guard"
            ));
        }
        if !routed_rust_job_block_any(workflow, job, |line| {
            line == "    needs: [admission, detect-docs-only]"
        }) {
            violations.push(format!(
                ".github/workflows/routed-rust.yml hosted job `{job}` must depend directly on admission and docs detection"
            ));
        }
    }
    if !routed_rust_job_block_any(workflow, "rust-github-tests", |line| {
        line == "    uses: ./.github/workflows/rust-test-shards.yml"
    }) {
        violations.push(
            ".github/workflows/routed-rust.yml hosted tests must use the local rust-test-shards.yml producer".to_string(),
        );
    }

    let scratch_tempfail_output = "scratch_status: ${{ steps.scratch.outputs.status }}";
    if !implementation_workflow.contains(scratch_tempfail_output) {
        violations.push(format!(
            "routed Rust implementation authority is missing self-hosted scratch tempfail output: `{scratch_tempfail_output}`"
        ));
    }

    if delegated {
        for job in ROUTED_RUST_IMPLEMENTATION_JOBS {
            if !routed_rust_job_block_any(workflow, job, |line| {
                line.trim_start().starts_with("runner-config:")
            }) {
                violations.push(format!(
                    ".github/workflows/routed-rust.yml delegated job `{job}` must pass the reusable runner-config input"
                ));
            }
        }
        for (job, _) in RUST_GATES_PROOF_JOBS {
            if !routed_rust_job_block_any(implementation_workflow, job, |line| {
                line == "    runs-on: ${{ fromJSON(inputs.runner-config) }}"
            }) {
                violations.push(format!(
                    "rust-gates.yml job `{job}` must convert the string runner-config input with fromJSON before assigning runs-on"
                ));
            }
        }
        if !implementation_workflow.contains(
            "runner-config:\n        description: JSON string or object accepted by jobs.<job_id>.runs-on.\n        required: true\n        type: string",
        ) {
            violations.push(
                "rust-gates.yml runner-config input must remain a required string contract for JSON runner values".to_string(),
            );
        }
        if workflow.matches("runner-config: '").count() < ROUTED_RUST_IMPLEMENTATION_JOBS.len() {
            violations.push(
                ".github/workflows/routed-rust.yml must pass JSON-string runner-config values to the hosted delegated job".to_string(),
            );
        }
        for (label, snippet) in [
            ("workflow_call trigger", "workflow_call:"),
            (
                "workflow_call scratch-status output",
                "      scratch_status:\n        value: ${{ jobs.rust-gates.outputs.scratch_status }}",
            ),
            ("disk-guard threshold input", "disk-guard-threshold:"),
            (
                "parameterized scratch free-space floor",
                "ci-disk-guard /mnt/ci-scratch \"${{ inputs.disk-guard-threshold }}\"",
            ),
        ] {
            if !implementation_workflow.contains(snippet) {
                violations.push(format!(
                    "{ROUTED_RUST_REUSABLE_WORKFLOW_PATH} is missing {label}: `{snippet}`"
                ));
            }
        }
        for value in [
            "runner-config: '\"ubuntu-latest\"'",
            "disk-guard-threshold: 0",
            "use-scratch: false",
            "test-shards: 2",
        ] {
            if !routed_rust_job_block_has_with_value(workflow, "rust-github", value) {
                violations.push(format!(
                    ".github/workflows/routed-rust.yml delegated job `rust-github` must pass `with.{value}`"
                ));
            }
        }
    }

    if !workflow.contains("- name: Upload docs-gate reports\n        if: always()") {
        violations.push(
            ".github/workflows/routed-rust.yml docs-gate artifacts must upload on both successful and failed docs runs".to_string(),
        );
    }
    if !implementation_workflow.contains("if: success() && inputs.run-advisory-reports") {
        violations.push(
            "rust-gates.yml advisory reports must require successful required proof and explicit opt-in".to_string(),
        );
    }
    for (job, upload) in RUST_GATES_PROOF_JOBS {
        let header = format!("      - name: {upload}");
        let mut in_upload = false;
        if !routed_rust_job_block_any(implementation_workflow, job, |line| {
            if line.starts_with("      - ") {
                in_upload = line == header;
            }
            in_upload && line == "        if: failure() || inputs.upload-success-artifacts"
        }) {
            violations.push(format!(
                "rust-gates.yml job `{job}` must retain failure artifacts and permit explicitly opted-in successful artifacts"
            ));
        }
    }

    let toolchain_temp_steps = implementation_workflow
        .matches("name: Prepare toolchain temp")
        .count();
    let toolchain_temp_mkdirs = implementation_workflow
        .matches("run: mkdir -p \"$TMPDIR\"")
        .count();
    if toolchain_temp_steps < implementation_copies || toolchain_temp_mkdirs < implementation_copies
    {
        violations.push(format!(
            "routed Rust implementation authority must include `Prepare toolchain temp` before setup; expected {implementation_copies} copy/copies, found {toolchain_temp_steps} step(s) and {toolchain_temp_mkdirs} mkdir command(s)"
        ));
    }

    let scratch_cargo_home =
        "CARGO_HOME: /mnt/ci-scratch/cargo-home/${{ github.run_id }}-${{ github.run_attempt }}";
    let scratch_cargo_homes = implementation_workflow.matches(scratch_cargo_home).count();
    let scratch_cargo_home_cleanups = implementation_workflow
        .matches("rm -rf \"$CARGO_HOME\" \"$CARGO_TARGET_DIR\" \"$TMPDIR\"")
        .count();
    if scratch_cargo_homes < implementation_copies
        || scratch_cargo_home_cleanups < implementation_copies
    {
        violations.push(format!(
            "routed Rust implementation authority must use scratch CARGO_HOME and clean it; expected {implementation_copies} copy/copies, found {scratch_cargo_homes} scratch home(s) and {scratch_cargo_home_cleanups} cleanup command(s)"
        ));
    }

    // Proof-routing slice 6 (docs/PROOF_ROUTING.md): every PR-evidence path must
    // emit the proof route as an advisory dry-run artifact. The command is
    // appended with `|| true` so a route-computation failure never fails the
    // lane. The hosted producer retains this advisory evidence; it never
    // skips required compilation, tests or other proof.
    let proof_route_dry_runs = implementation_workflow
        .matches("cargo xtask proof route --base \"$BASE_SHA\" --head \"$HEAD_SHA\" || true")
        .count();
    let expected_proof_route_dry_runs = 1;
    if proof_route_dry_runs < expected_proof_route_dry_runs {
        violations.push(format!(
            "routed Rust implementation authority must emit the advisory proof-route dry-run artifact (`cargo xtask proof route --base \"$BASE_SHA\" --head \"$HEAD_SHA\" || true`); expected {expected_proof_route_dry_runs} copy/copies, found {proof_route_dry_runs}"
        ));
    }

    // Issue #2230 (PR #2228 hang): every routed-rust job carries an explicit
    // job deadline so a hung step fails the job in bounded time instead of
    // holding the required aggregate check open indefinitely. The check is
    // anchored to each named job block, not a global occurrence count: a
    // duplicate or stray `timeout-minutes:` token elsewhere cannot stand in
    // for a job that lost its deadline.
    for job in ROUTED_RUST_DEADLINE_JOBS {
        if delegated_jobs.contains(&job) {
            continue;
        }
        if !routed_rust_job_block_has_deadline(workflow, job) {
            violations.push(format!(
                ".github/workflows/routed-rust.yml job `{job}` must set an explicit `timeout-minutes` job deadline so a hung step fails in bounded time"
            ));
        }
    }
    if delegated {
        let reusable_jobs = reusable_workflow_jobs(implementation_workflow);
        if reusable_jobs.is_empty() {
            violations.push(format!(
                "{ROUTED_RUST_REUSABLE_WORKFLOW_PATH} deadline check analyzed zero `jobs:` entries"
            ));
        }
        for job in reusable_jobs
            .into_iter()
            .filter(|job| !routed_rust_job_block_has_deadline(implementation_workflow, job))
        {
            violations.push(format!(
                "{ROUTED_RUST_REUSABLE_WORKFLOW_PATH} job `{job}` must set an explicit `timeout-minutes` deadline"
            ));
        }
    }

    if let Some(settings) = settings
        && (settings.contains("name: ripr-swarm") || settings.contains("Ripr Rust Small Result"))
    {
        if !settings.contains("Ripr Rust Small Result") {
            violations.push(
                ".github/settings.yml must require the normalized `Ripr Rust Small Result` check for ripr-swarm".to_string(),
            );
        }
        for forbidden in [
            "Route Ripr Rust Small",
            "Ripr Rust Small on CX43",
            "Ripr Rust Small on CPX42",
            "Ripr Rust Small on CX53",
            "Ripr Rust Small on GitHub Hosted",
        ] {
            if settings.contains(forbidden) {
                violations.push(format!(
                    ".github/settings.yml must not require conditional implementation job `{forbidden}`"
                ));
            }
        }
    }

    if let Some(lane_whitelist) = lane_whitelist
        && lane_whitelist.contains("routed-rust-small")
    {
        if !lane_whitelist.contains("workflow = \".github/workflows/routed-rust.yml\"") {
            violations.push(
                "policy/ci-lane-whitelist.toml must point `routed-rust-small` at `.github/workflows/routed-rust.yml`".to_string(),
            );
        }
        if !lane_whitelist.contains("jobs = [\"Ripr Rust Small Result\"]") {
            violations.push(
                "policy/ci-lane-whitelist.toml must list only `Ripr Rust Small Result` for the routed Rust lane".to_string(),
            );
        }
    }

    violations.extend(routed_rust_ready_event_contract_violations(workflow));

    violations.sort();
    violations.dedup();
    violations
}

/// Count lines that pin a retired major by commit SHA, e.g.
/// `actions/checkout@<40 hex> # v4.2.0` for the retired `actions/checkout@v4`.
///
/// SHA pinning (#11692) removes the literal `owner/repo@vN` text this gate
/// matches, so the pin's trailing version comment is the only place the major
/// is still recorded. The comment must start with `v<major>` followed by a
/// non-digit or the end of the line, so `# v40.1.0` does not read as `v4`.
fn pinned_retired_ref_count(text: &str, old_ref: &str) -> usize {
    let Some((action, major)) = old_ref.split_once('@') else {
        return 0;
    };
    let prefix = format!("{action}@");
    text.lines()
        .filter(|line| {
            let Some(rest) = line.split_once(prefix.as_str()).map(|(_, rest)| rest) else {
                return false;
            };
            let Some((sha, comment)) = rest.split_once('#') else {
                return false;
            };
            if !is_full_commit_sha(sha.trim()) {
                return false;
            }
            comment
                .trim()
                .strip_prefix(major)
                .is_some_and(|tail| !tail.starts_with(|ch: char| ch.is_ascii_digit()))
        })
        .count()
}

pub fn workflow_runtime_violations(
    path: &str,
    text: &str,
    allowlist: &BTreeMap<(String, String), usize>,
) -> Vec<String> {
    let mut violations = Vec::new();
    for (old_ref, new_ref) in deprecated_workflow_action_refs() {
        let count = text.matches(old_ref).count() + pinned_retired_ref_count(text, old_ref);
        if count > 0 {
            violations.push(format!(
                "{path} uses deprecated action runtime ref `{old_ref}` {count} time(s); use `{new_ref}`"
            ));
        }
    }

    if is_extension_node_workflow(path) {
        for (line_number, line) in text.lines().enumerate() {
            let trimmed = line.trim();
            if matches!(
                trimmed,
                "node-version: 20" | "node-version: '20'" | "node-version: \"20\""
            ) {
                violations.push(format!(
                    "{path}:{} uses Node 20 for extension tooling; use Node 24",
                    line_number + 1
                ));
            }
        }
    }

    for pattern in workflow_runtime_exception_patterns() {
        let count = text.matches(pattern).count();
        if count == 0 {
            continue;
        }
        let allowed = allowlist
            .get(&(path.to_string(), pattern.to_string()))
            .copied()
            .unwrap_or(0);
        if count > allowed {
            violations.push(format!(
                "{path} uses `{pattern}` {count} time(s), allowed {allowed}; add a reviewed workflow action runtime exception or upgrade the action"
            ));
        }
    }

    for ((allowed_path, pattern), allowed) in allowlist {
        if allowed_path != path {
            continue;
        }
        if !workflow_runtime_exception_patterns().contains(&pattern.as_str()) {
            violations.push(format!(
                "policy/workflow_action_runtime_allowlist.txt has unsupported exception `{pattern}` for {allowed_path}"
            ));
            continue;
        }
        let count = text.matches(pattern).count();
        if count > *allowed {
            violations.push(format!(
                "{path} uses `{pattern}` {count} time(s), allowed {allowed}"
            ));
        }
    }

    violations.sort();
    violations.dedup();
    violations
}

pub fn deprecated_workflow_action_refs() -> &'static [(&'static str, &'static str)] {
    &[
        ("actions/checkout@v4", "actions/checkout@v6"),
        ("actions/setup-node@v4", "actions/setup-node@v6"),
        ("actions/upload-artifact@v4", "actions/upload-artifact@v7"),
        (
            "actions/download-artifact@v4",
            "actions/download-artifact@v8",
        ),
        ("codecov/codecov-action@v4", "codecov/codecov-action@v6"),
    ]
}

pub fn workflow_runtime_exception_patterns() -> &'static [&'static str] {
    &["actions/dependency-review-action@"]
}

pub fn is_extension_node_workflow(path: &str) -> bool {
    matches!(
        path,
        ".github/workflows/ci.yml" | ".github/workflows/publish-extension.yml"
    )
}

pub fn json_string_field(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(json_scalar_as_string)
}

pub fn json_usize_field(value: &Value, key: &str) -> Option<usize> {
    value.get(key).and_then(json_scalar_as_usize)
}

pub fn read_json_value(path: &Path) -> Result<Value, String> {
    let text = read_text_lossy(path)?;
    serde_json::from_str(&text)
        .map_err(|err| format!("failed to parse JSON from {}: {err}", normalize_path(path)))
}

pub fn json_scalar_as_string(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

pub fn json_scalar_as_usize(value: &Value) -> Option<usize> {
    match value {
        Value::Number(number) => number
            .as_u64()
            .and_then(|value| usize::try_from(value).ok()),
        Value::String(text) => text.trim().parse::<usize>().ok(),
        _ => None,
    }
}

pub fn write_report(file_name: &str, body: &str) -> Result<(), String> {
    write_report_in(&reports_dir(), file_name, body)
}

/// `write_report` against an explicit report directory, so parameterized
/// pipelines (and their tests) can target a hermetic location.
pub fn write_report_in(directory: &Path, file_name: &str, body: &str) -> Result<(), String> {
    fs::create_dir_all(directory).map_err(|err| {
        format!(
            "failed to create {}: {err}\nrerun with `cargo xtask shape` after fixing directory permissions",
            directory.display()
        )
    })?;
    let path = directory.join(file_name);
    fs::write(&path, body).map_err(|err| {
        format!(
            "failed to write {}: {err}\nrerun with `cargo xtask shape` after fixing file permissions",
            path.display()
        )
    })
}

pub fn reports_dir() -> PathBuf {
    Path::new("target").join("ripr").join("reports")
}

pub fn read_count_allowlist(path: &str) -> Result<BTreeMap<(String, String), usize>, String> {
    let text = read_text_lossy(Path::new(path))?;
    parse_count_allowlist(path, &text)
}

pub fn parse_count_allowlist(
    path: &str,
    text: &str,
) -> Result<BTreeMap<(String, String), usize>, String> {
    let mut allowed = BTreeMap::new();
    let mut first_line = BTreeMap::new();
    for (line_number, line) in text.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let parts = trimmed.split('|').collect::<Vec<_>>();
        if parts.len() != 4 {
            return Err(format!(
                "{path}:{} expected path|pattern|max_count|reason",
                line_number + 1
            ));
        }
        let max_count = parts[2]
            .parse::<usize>()
            .map_err(|err| format!("{path}:{} invalid max_count: {err}", line_number + 1))?;
        insert_unique_count_allowlist_row(
            &mut allowed,
            &mut first_line,
            path,
            line_number + 1,
            parts[0],
            parts[1],
            max_count,
        )?;
    }
    Ok(allowed)
}

pub fn insert_unique_count_allowlist_row(
    allowed: &mut BTreeMap<(String, String), usize>,
    first_line: &mut BTreeMap<(String, String), usize>,
    source_path: &str,
    line_number: usize,
    row_path: &str,
    pattern: &str,
    max_count: usize,
) -> Result<(), String> {
    let key = (normalize_slashes(row_path), pattern.to_string());
    if let Some(&first) = first_line.get(&key) {
        return Err(format!(
            "{source_path}:{line_number} path|pattern `{row_path}|{pattern}` is duplicated (first declared near line {first})"
        ));
    }
    first_line.insert(key.clone(), line_number);
    allowed.insert(key, max_count);
    Ok(())
}

pub fn read_workflow_budgets(path: &str) -> Result<BTreeMap<String, WorkflowBudget>, String> {
    let text = read_text_lossy(Path::new(path))?;
    // Preserve the validator's existing last-record-wins policy. Applicability
    // consumes the lossless records below and treats duplicate keys as ambiguous.
    Ok(parse_workflow_budgets(path, &text)?
        .into_iter()
        .map(|budget| (budget.path.clone(), budget))
        .collect())
}

pub fn parse_workflow_budgets(path: &str, text: &str) -> Result<Vec<WorkflowBudget>, String> {
    let mut records = Vec::new();
    for (line_number, line) in text.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let parts = trimmed.split('|').collect::<Vec<_>>();
        if parts.len() != 3 {
            return Err(format!(
                "{path}:{} expected path|max_non_empty_lines|reason",
                line_number + 1
            ));
        }
        let max_non_empty_lines = parts[1].parse::<usize>().map_err(|err| {
            format!(
                "{path}:{} invalid max_non_empty_lines: {err}",
                line_number + 1
            )
        })?;
        let budget = WorkflowBudget {
            path: normalize_slashes(parts[0]),
            max_non_empty_lines,
            reason: parts[2].trim().to_string(),
        };
        if budget.reason.is_empty() {
            return Err(format!(
                "{path}:{} reason must not be empty",
                line_number + 1
            ));
        }
        records.push(budget);
    }
    Ok(records)
}

pub fn collect_files(root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut files = Vec::new();
    collect_files_inner(root, root, &mut files)?;
    Ok(files)
}

pub fn collect_files_inner(
    root: &Path,
    path: &Path,
    files: &mut Vec<PathBuf>,
) -> Result<(), String> {
    walk_files(
        root,
        path,
        files,
        &|path| fs::metadata(path),
        &should_skip_path,
    )
}

/// Archive-bound checks must never follow a candidate link outside the staged tree.
pub(crate) fn collect_regular_files(root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut files = Vec::new();
    match regular_metadata(root) {
        Ok(_) => walk_files(root, root, &mut files, &regular_metadata, &should_skip_path)?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
        Err(error) => return Err(format!("cannot inspect {}: {error}", root.display())),
    }
    Ok(files)
}

pub(crate) fn regular_metadata(path: &Path) -> std::io::Result<fs::Metadata> {
    let metadata = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(std::io::Error::other(
                "expected a regular file or directory",
            ));
        }
    }
    if !(metadata.is_dir() || metadata.is_file()) {
        return Err(std::io::Error::other(
            "expected a regular file or directory",
        ));
    }
    Ok(metadata)
}

fn walk_files(
    root: &Path,
    path: &Path,
    files: &mut Vec<PathBuf>,
    inspect: &impl Fn(&Path) -> std::io::Result<fs::Metadata>,
    skip: &impl Fn(&str) -> bool,
) -> Result<(), String> {
    let normalized = normalize_path(path);
    let relative = path.strip_prefix(root).unwrap_or(path);
    let relative_normalized = normalize_path(relative);
    if skip(&relative_normalized) {
        return Ok(());
    }
    let metadata = inspect(path).map_err(|err| format!("failed to inspect {normalized}: {err}"))?;
    if metadata.is_file() {
        files.push(path.to_path_buf());
        return Ok(());
    }
    if metadata.is_dir() {
        for entry in
            fs::read_dir(path).map_err(|err| format!("failed to read {normalized}: {err}"))?
        {
            let entry = entry.map_err(|err| format!("failed to read {normalized}: {err}"))?;
            walk_files(root, &entry.path(), files, inspect, skip)?;
        }
    }
    Ok(())
}

pub fn should_skip_path(path: &str) -> bool {
    path == ".git"
        || path.starts_with(".git/")
        || path == ".claude"
        || path.starts_with(".claude/")
        || path == "target"
        || path.starts_with("target/")
        || path.ends_with("/target")
        || path.contains("/target/")
        || path == ".ripr/release"
        || path.starts_with(".ripr/release/")
        || path.ends_with("/.vscode-test")
        || path.contains("/.vscode-test/")
        || path.ends_with("/node_modules")
        || path.contains("/node_modules/")
        || path.ends_with("/out")
        || path.contains("/out/")
        || path.ends_with("/dist")
        || path.contains("/dist/")
}

pub fn read_text_lossy(path: &Path) -> Result<String, String> {
    let bytes =
        fs::read(path).map_err(|err| format!("failed to read {}: {err}", path.display()))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

pub fn normalize_path(path: &Path) -> String {
    normalize_slashes(&path.to_string_lossy())
        .trim_start_matches("./")
        .to_string()
}

pub fn normalize_slashes(value: &str) -> String {
    value.replace('\\', "/")
}

pub fn shell_fetch_tool_name() -> &'static str {
    concat!("cu", "rl")
}

pub fn extract_workflow_run_blocks(text: &str) -> Vec<RunBlock> {
    let lines = text.lines().collect::<Vec<_>>();
    let mut blocks = Vec::new();
    let mut idx = 0usize;
    while idx < lines.len() {
        let line = lines[idx];
        let trimmed = line.trim_start();
        if let Some(rest) = workflow_run_value(trimmed) {
            let indent = line.len() - trimmed.len();
            let run_value = rest.trim();
            if run_value == "|" || run_value == ">" || run_value == "|-" || run_value == ">-" {
                let mut block_lines = Vec::new();
                let mut next_idx = idx + 1;
                while next_idx < lines.len() {
                    let next = lines[next_idx];
                    let next_trimmed = next.trim_start();
                    let next_indent = next.len() - next_trimmed.len();
                    if !next_trimmed.is_empty() && next_indent <= indent {
                        break;
                    }
                    block_lines.push(next_trimmed.to_string());
                    next_idx += 1;
                }
                let non_empty_lines = block_lines
                    .iter()
                    .filter(|value| !value.trim().is_empty())
                    .count();
                blocks.push(RunBlock {
                    line_number: idx + 1,
                    non_empty_lines,
                    text: block_lines.join("\n"),
                });
                idx = next_idx;
                continue;
            }
            blocks.push(RunBlock {
                line_number: idx + 1,
                non_empty_lines: usize::from(!run_value.is_empty()),
                text: run_value.to_string(),
            });
        }
        idx += 1;
    }
    blocks
}

pub fn workflow_run_value(trimmed_line: &str) -> Option<&str> {
    trimmed_line
        .strip_prefix("run:")
        .or_else(|| trimmed_line.strip_prefix("- run:"))
}

#[derive(Debug, PartialEq, Eq)]
pub struct WorkflowBudget {
    pub path: String,
    pub max_non_empty_lines: usize,
    pub reason: String,
}

#[derive(Debug)]
pub struct RunBlock {
    pub line_number: usize,
    pub non_empty_lines: usize,
    pub text: String,
}

#[derive(Clone, Debug)]
pub enum FixKind {
    #[allow(dead_code, reason = "test-only variant")]
    AutoFixable,
    AuthorDecisionRequired,
    ReviewerDecisionRequired,
    PolicyExceptionRequired,
}

pub struct PolicyReportSpec<'a> {
    pub report_file: &'a str,
    pub check: &'a str,
    pub why_it_matters: &'a str,
    pub fix_kind: FixKind,
    pub recommended_fixes: &'a [&'a str],
    pub rerun_command: &'a str,
    pub exception_template: Option<&'a str>,
}

#[cfg(test)]
mod workflow_tests;

#[cfg(test)]
#[path = "../test_support.rs"]
mod test_support;
