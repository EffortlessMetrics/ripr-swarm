//! Gap-bound TypeScript and Python repair start (#9103, RIPR-SPEC-0311; #10373).
//!
//! The seam inventory behind `ripr repair` is built from the Rust index only,
//! so a TypeScript or Python finding has no seam to bind. A finding whose
//! GapRecord passes the shared agent-packet validator can instead start a
//! repair attempt bound to its canonical gap id and the diff base `ripr check`
//! analyzed. TypeScript records come from the preview packet projection;
//! Python records from the gap ledger's check-output projection of the same
//! run (#10373). This module is the one place that decides whether a finding is
//! startable that way and spells the start command; `ripr check` (the printed
//! start line), `ripr agent repair --gap-id --phase before` (the attempt) and
//! `ripr agent status` (recovery text) all consume it, so they cannot drift.
//!
//! It owns no actionability decision: [`validate_agent_gap_record_repair_packet`]
//! is the only start authority, and a record it refuses yields no start.

use crate::agent::loop_commands::shell_arg;
use crate::domain::Finding;
use crate::output::agent_seam_packets::validate_agent_gap_record_repair_packet;
use crate::output::gap_decision_ledger::GapRecord;
use crate::output::typescript_packet_projection::{
    typescript_canonical_gap_id, typescript_gap_record_for,
};
use std::path::Path;

/// The canonical-gap prefix of a TypeScript gap-bound repair start
/// (`typescript_canonical_gap_id` of a preview finding). Python gaps use
/// [`PYTHON_GAP_BOUND_PREFIX`].
pub(crate) const GAP_BOUND_REPAIR_GAP_PREFIX: &str = "gap:typescript:typescript_preview:";

/// Whether `id` is a canonical gap-bound repair subject: the TypeScript
/// preview prefix followed by a non-empty, whitespace-free hash, or a Python
/// gap per [`is_python_gap_bound_subject`]. The one
/// predicate behind the CLI admission, the seam-gate bypass and the restart
/// spelling, so a forged or foreign id never reads as a gap subject.
pub(crate) fn is_gap_bound_subject(id: &str) -> bool {
    id.strip_prefix(GAP_BOUND_REPAIR_GAP_PREFIX)
        .is_some_and(|rest| {
            !rest.is_empty() && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        })
        || is_python_gap_bound_subject(id)
}

/// The canonical-gap prefix of a Python gap (`gap:python:<file>:<owner>:...`
/// as `ripr check` prints it, #10373).
pub(crate) const PYTHON_GAP_BOUND_PREFIX: &str = "gap:python:";

/// Whether `id` is a canonical Python gap a gap-bound start may name. Its
/// components are source text (`units>=20`, `amount > threshold`), so only
/// an empty or control-character tail is refused here; the start itself
/// resolves the id against the live findings and refuses any it cannot find.
pub(crate) fn is_python_gap_bound_subject(id: &str) -> bool {
    id.strip_prefix(PYTHON_GAP_BOUND_PREFIX)
        .is_some_and(|rest| !rest.trim().is_empty() && !rest.chars().any(char::is_control))
}

/// The wire spelling of the artifact the before snapshot of a gap-bound
/// attempt is produced as: the same producer as
/// `ripr check --base <ref> --format check-findings-json`.
pub(crate) const GAP_BOUND_BEFORE_SNAPSHOT_FILE: &str = "before.check-findings.json";

/// The after-phase counterpart of [`GAP_BOUND_BEFORE_SNAPSHOT_FILE`]: the
/// same producer's artifact, written by `ripr agent repair --phase after`.
pub(crate) const GAP_BOUND_AFTER_SNAPSHOT_FILE: &str = "after.check-findings.json";

/// The workflow-side copy of a gap-bound attempt's repair packet. Distinct
/// from the seam loop's `agent-packet.json` so a gap-bound start never
/// overwrites a seam-bound projection nor makes `ripr agent status` read a
/// gap id as a seam it can build `--seam-id` commands for.
pub(crate) const GAP_BOUND_PACKET_ARTIFACT: &str = "target/ripr/workflow/gap-repair-packet.json";

/// The manifest artifact role carrying that snapshot. Distinct from the
/// seam-bound `before_snapshot` role (a repo-exposure document) so no
/// consumer reads one artifact kind as the other.
pub(crate) const GAP_BOUND_BEFORE_SNAPSHOT_ROLE: &str = "before_check_findings";

/// Whether check reads a finding as unreached or limited: the producer's named
/// limitation, or an unknown/no-path class. This is a reading of what check
/// knows (wording and ranking), not start eligibility: a no-path finding whose
/// owner nothing in the workspace calls is still unreached here (#15926).
pub(crate) fn finding_reads_unreached_or_limited(finding: &Finding) -> bool {
    finding.static_limit_kind.is_some()
        || matches!(
            finding.class,
            crate::domain::ExposureClass::NoStaticPath
                | crate::domain::ExposureClass::InfectionUnknown
                | crate::domain::ExposureClass::PropagationUnknown
                | crate::domain::ExposureClass::StaticUnknown
        )
}

/// Whether a finding is static-limited for repair starts: check reads it as
/// unreached or limited ([`finding_reads_unreached_or_limited`]) and offers no
/// start for it, so the before phase must not accept one either.
///
/// #15926: a changed owner nothing in the workspace names (RIPR-SPEC-0219) is
/// a test-side gap, not a static limit: check knows no test reaches it, and
/// the work is writing that test. The human triage already reads it so
/// (#14919); the repair route and the repair screen now agree, so check,
/// bare repair, pilot and the card offer the same start. Wording and ranking
/// that speak to reachability read [`finding_reads_unreached_or_limited`].
pub(crate) fn finding_is_static_limited(finding: &Finding) -> bool {
    !finding.is_unreferenced_no_static_path() && finding_reads_unreached_or_limited(finding)
}

/// The GapRecord of a finding that may start a gap-bound repair, or `None` when
/// the finding is limited or projects no record. The record is not checked
/// against a workspace yet: [`startable_typescript_gap_record_in`] does that.
pub(crate) fn startable_typescript_gap_record(finding: &Finding) -> Option<GapRecord> {
    if finding_is_static_limited(finding) {
        return None;
    }
    typescript_gap_record_for(finding)
}

/// [`startable_typescript_gap_record`], and the shared repair validator accepts
/// the record. The repair gate resolves the packet against `root`: the start
/// must edit a file that exists in this workspace.
pub(crate) fn startable_typescript_gap_record_in(
    finding: &Finding,
    root: &Path,
) -> Option<GapRecord> {
    let record = startable_typescript_gap_record(finding)?;
    validate_agent_gap_record_repair_packet(&record, root).ok()?;
    Some(record)
}

/// Run the diff-scoped analysis the default human `ripr check` runs for
/// `root` (the live diff source selection included; `base: None` lets the
/// loader resolve the default base exactly as check does). The one analysis
/// behind a gap-bound before snapshot and behind the start admission that
/// `ripr agent status` consults (#10001), so they cannot drift. With no
/// `base` on a clean checkout of the comparison base, it rescopes to the last
/// commit under check's own guards (#13644, #16082), as the bare human check
/// does.
pub(crate) fn default_check_output(
    root: &std::path::Path,
    base: Option<&str>,
    config: &crate::config::RiprConfig,
) -> Result<super::CheckOutput, String> {
    default_check_output_with_perl_facts(root, base, config, None)
}

/// Like [`default_check_output`], but honors an explicit Perl facts packet so
/// managed exporters are not started when the operator selected one (#22168).
pub(crate) fn default_check_output_with_perl_facts(
    root: &std::path::Path,
    base: Option<&str>,
    config: &crate::config::RiprConfig,
    perl_facts_path: Option<&std::path::Path>,
) -> Result<super::CheckOutput, String> {
    let mut input = super::CheckInput {
        root: root.to_path_buf(),
        base: base.map(str::to_string),
        git_timeout: Some(super::default_cli_git_timeout()),
        ..super::CheckInput::default()
    };
    if let Some(path) = perl_facts_path {
        input.perl_facts_path = Some(path.to_path_buf());
    }
    crate::config::apply_to_check_input(
        &mut input,
        config,
        crate::config::CheckInputExplicit::default(),
    );
    let worktree_run = super::diff_source::select_live_diff_source(
        &input.root,
        super::diff_source::DiffSourceRequest::Default,
        input.git_timeout,
    )
    .is_working_tree();
    let scope = if worktree_run {
        super::AnalysisProgressScope::Worktree
    } else {
        super::AnalysisProgressScope::Diff
    };
    let rescope_input = (base.is_none() && !worktree_run).then(|| {
        let mut retry = input.clone();
        retry.base = Some(super::diff_source::LAST_COMMIT_BASE.to_string());
        retry
    });
    let git_timeout = input.git_timeout;
    let mut output = super::check_with_progress_core(input, config, scope, None, false)
        .map_err(|error| error.to_string())?;
    if let Some(retry) = rescope_input
        && super::diff_source::last_commit_fallback_applies(&output, root, git_timeout)
    {
        // Check prints the retry's own stderr notes only when it replaces
        // the shown output; this caller shows none of check's stderr, so
        // they are dropped either way.
        let (retried, _disclosures) = crate::analysis::capture_disclosures(|| {
            super::check_with_progress_core(retry, config, scope, None, false)
        });
        if let Ok(retried) = retried
            && retried
                .analysis_outcome
                .as_ref()
                .is_some_and(|outcome| outcome.counts.changed_file_count > 0)
        {
            output = retried;
        }
    }
    // The same disclosure normalization `ripr check` applies: a working-tree
    // read analyzed the live files, so the committed-history flag is off.
    if worktree_run {
        output.unanalyzed_working_tree = false;
    }
    Ok(output)
}

/// The gap-bound start the next default `ripr check --root` would print for
/// `root`, or `None` when it would print none or the analysis cannot decide
/// (fail-closed: the caller keeps its "no start" wording). Admission is the
/// check pipeline's own, [`selected_gap_bound_route`].
///
/// [`selected_gap_bound_route`]: super::task_first::selected_gap_bound_route
pub(crate) fn default_check_gap_start(root: &std::path::Path) -> Option<super::GapRepairRoute> {
    let config = crate::config::load_for_root(root).ok()?;
    let output = default_check_output(root, None, &config).ok()?;
    super::task_first::selected_gap_bound_route(&output, &config)
}

/// What a canonical gap id resolves to among one check run's findings.
pub(crate) enum GapStartLookup {
    /// A finding carries this gap and its record validates.
    Ready(Box<GapRecord>),
    /// No finding of this run carries the gap: the id is stale or belongs to
    /// another diff.
    NoSuchGap,
    /// A finding carries the gap but its repair packet is not ready.
    NotReady { reason: String },
}

/// Resolve `gap_id` among `findings` through the shared projection and
/// validator. The record is projected from the live finding (never from a
/// stored ledger) and the shared repair validator binds it to `root`.
/// Fail-closed: anything but a validated record is not a start.
/// The printed start line replays only `--base` and `--root`; the finding is
/// re-derived from the live diff, so a drifted tree can refuse here.
pub(crate) fn lookup_gap_start(findings: &[Finding], gap_id: &str, root: &Path) -> GapStartLookup {
    let mut matching = findings
        .iter()
        .filter(|finding| typescript_canonical_gap_id(&finding.id) == gap_id);
    let Some(finding) = matching.next() else {
        return GapStartLookup::NoSuchGap;
    };
    if matching.next().is_some() {
        return GapStartLookup::NotReady {
            reason: "several findings carry this gap id".to_string(),
        };
    }
    if finding_is_static_limited(finding) {
        return GapStartLookup::NotReady {
            reason: "the finding is static-limited, so `ripr check` offers no start for it"
                .to_string(),
        };
    }
    let Some(record) = typescript_gap_record_for(finding) else {
        return GapStartLookup::NotReady {
            reason: "the finding projects no complete TypeScript repair record".to_string(),
        };
    };
    match validate_agent_gap_record_repair_packet(&record, root) {
        Ok(()) => GapStartLookup::Ready(Box::new(record)),
        Err(reason) => GapStartLookup::NotReady { reason },
    }
}

/// The validated GapRecord of a Python finding that may start a gap-bound
/// repair (#10373), or `None`. The record is projected from check JSON for
/// the finding alone, but the lookup sees every finding of the run, so a gap
/// id two findings share is refused here exactly as the before phase that
/// replays the start refuses it: both consult [`lookup_python_gap_start`].
pub(crate) fn startable_python_gap_record(
    output: &super::CheckOutput,
    config: &crate::config::RiprConfig,
    finding: &Finding,
) -> Option<GapRecord> {
    if finding.language != Some(crate::domain::LanguageId::Python)
        || finding_is_static_limited(finding)
    {
        return None;
    }
    let gap_id = finding.canonical_gap.as_ref()?.id.clone();
    let mut single = output.clone();
    single.findings = vec![finding.clone()];
    let check_json = crate::output::json::render_with_config(&single, config, None);
    match lookup_python_gap_start(
        &output.findings,
        &check_json,
        &output.root.to_string_lossy(),
        &gap_id,
    ) {
        GapStartLookup::Ready(record) => Some(*record),
        GapStartLookup::NoSuchGap | GapStartLookup::NotReady { .. } => None,
    }
}

/// The ids of every Python finding in `output` that
/// [`startable_python_gap_record`] admits, for a surface that lists many
/// findings at once (the editor): the run is rendered once instead of once per
/// finding. An `exposed` finding never starts a repair, as in `ripr check`.
pub(crate) fn startable_python_finding_ids(
    output: &super::CheckOutput,
    config: &crate::config::RiprConfig,
) -> std::collections::BTreeSet<String> {
    let may_start = |finding: &Finding| {
        finding.class != crate::domain::ExposureClass::Exposed
            && crate::output::python_repair_card::python_repair_card(finding).is_some()
    };
    if !output.findings.iter().any(may_start) {
        return std::collections::BTreeSet::new();
    }
    let mut candidates = output.clone();
    candidates.findings.retain(may_start);
    let check_json = crate::output::json::render_with_config(&candidates, config, None);
    let records = python_check_records(&check_json, &output.root.to_string_lossy());
    candidates
        .findings
        .iter()
        .filter(|finding| {
            finding.canonical_gap.as_ref().is_some_and(|gap| {
                matches!(
                    resolve_python_gap_start(&output.findings, &records, &gap.id, &output.root),
                    GapStartLookup::Ready(_)
                )
            })
        })
        .map(|finding| finding.id.clone())
        .collect()
}

/// Resolve a canonical Python `gap_id` among one check run's `findings`
/// (#10373). The record is the one the gap ledger projects from the same
/// run's check JSON (`check_json`, the before snapshot's own bytes) for
/// `root`, and [`validate_agent_gap_record_repair_packet`] is the only authority on
/// whether it may start: the same record and validator `ripr reports
/// gap-ledger --check-output` and the agent packet queue use. Fail-closed:
/// anything but exactly one current finding and one validated record is not
/// a start.
pub(crate) fn lookup_python_gap_start(
    findings: &[Finding],
    check_json: &str,
    root: &str,
    gap_id: &str,
) -> GapStartLookup {
    resolve_python_gap_start(
        findings,
        &python_check_records(check_json, root),
        gap_id,
        Path::new(root),
    )
}

/// The Python gap records one check run projects, or why it projects none.
fn python_check_records(check_json: &str, root: &str) -> Result<Vec<GapRecord>, String> {
    let mut records =
        crate::output::gap_decision_ledger::check_output_gap_records(check_json, root)?;
    records.retain(|record| record.language == "python");
    Ok(records)
}

fn resolve_python_gap_start(
    findings: &[Finding],
    records: &Result<Vec<GapRecord>, String>,
    gap_id: &str,
    root: &Path,
) -> GapStartLookup {
    let mut matching = findings.iter().filter(|finding| {
        finding.language == Some(crate::domain::LanguageId::Python)
            && finding
                .canonical_gap
                .as_ref()
                .is_some_and(|gap| gap.id == gap_id)
    });
    let Some(finding) = matching.next() else {
        return GapStartLookup::NoSuchGap;
    };
    if matching.next().is_some() {
        return GapStartLookup::NotReady {
            reason: "several findings carry this gap id".to_string(),
        };
    }
    if finding_is_static_limited(finding) {
        return GapStartLookup::NotReady {
            reason: "the finding is static-limited, so `ripr check` offers no start for it"
                .to_string(),
        };
    }
    let records = match records {
        Ok(records) => records,
        Err(error) => {
            return GapStartLookup::NotReady {
                reason: format!("the check findings project no gap records: {error}"),
            };
        }
    };
    let mut records = records
        .iter()
        .filter(|record| record.canonical_gap_id == gap_id);
    let (Some(record), None) = (records.next(), records.next()) else {
        return GapStartLookup::NotReady {
            reason: "the finding projects no single complete Python repair record".to_string(),
        };
    };
    match validate_agent_gap_record_repair_packet(record, root) {
        Ok(()) => GapStartLookup::Ready(Box::new(record.clone())),
        Err(reason) => GapStartLookup::NotReady {
            reason: python_not_ready_reason(finding, record, reason),
        },
    }
}

/// The validator's bare decline token in plain words for a start refusal
/// (#19533). `is not agent-packet eligible: not_repairable` says nothing a
/// reader can act on, so this refusal names what is absent instead; any detail
/// the owner appended is kept. Every other reason passes through unchanged:
/// the `is not agent-packet eligible: <reason>` sentence is the wording the
/// check surfaces and the scripted journeys already carry for a named reason,
/// and the shared validator keeps its wire tokens for the gap ledger and
/// editor surfaces.
pub(crate) fn plain_not_ready_reason(reason: &str) -> String {
    const BARE: &str = "is not agent-packet eligible: not_repairable";
    match reason.strip_prefix(BARE) {
        Some(tail) if tail.is_empty() || tail.starts_with(' ') || tail.starts_with('.') => {
            format!("ripr has no bounded repair route and verify command for this gap{tail}")
        }
        _ => reason.to_string(),
    }
}

/// The refusal reason for a Python gap the shared readiness owner declined
/// (#13790). The decision is already made; this only names why when the
/// record says the finding has no repair card and the finding's Missing check
/// says the changed predicate holds several comparisons, and adds the
/// by-hand test shape, and adds the shared generic explanation when the ledger
/// would. A finding whose boundary input the producer could not
/// place (#10985; since #14345 every several-comparison predicate) gets the
/// conditional inspect-and-run step instead. Uncredited-boundary and operand
/// declines keep the owner's reason unchanged.
fn python_not_ready_reason(finding: &Finding, record: &GapRecord, reason: String) -> String {
    let no_card = record.static_limit_kind.as_deref()
        == Some(
            crate::output::gap_decision_ledger::PYTHON_REPAIR_CARD_UNAVAILABLE_STATIC_LIMIT_KIND,
        );
    if !no_card || !finding.activation.missing_discriminators.is_empty() {
        return reason;
    }
    let unplaced = crate::domain::ConfidenceCap::BoundaryInputNotEstablished;
    if finding.confidence_basis.contains(&unplaced) {
        return format!(
            "{reason} ({}). By hand: {}.",
            finding
                .missing
                .first()
                .cloned()
                .unwrap_or_else(|| unplaced.summary(finding.language)),
            crate::output::gap_vocabulary::INSPECT_BOUNDARY_INPUTS
        );
    }
    if crate::output::human::uncredited_boundary_test(&finding.evidence).is_some()
        || crate::output::human::unresolved_boundary_operand(&finding.missing).is_some()
        || crate::output::human::has_unresolved_strong_calls(&finding.missing)
    {
        return reason;
    }
    match crate::output::human::multi_comparison_predicate(&finding.missing) {
        Some(predicate) => format!(
            "{reason} ({}).\nBy hand: {}",
            predicate.reason(),
            predicate.manual_test_shape()
        ),
        None => format!(
            "{reason} ({})",
            crate::output::human::python_no_card_generic_reason(&finding.missing)
        ),
    }
}

/// The exact gap-bound repair start: `--gap-id` and the diff `--base` the
/// check ran against replace `--seam-id`. `store_flag` is the already-quoted
/// ` --store ...` fragment (empty for the repository-local default).
pub(crate) fn gap_bound_start_command(
    root_display: &str,
    store_flag: &str,
    gap_id: &str,
    base: &str,
) -> String {
    format!(
        "ripr agent repair --gap-id {} --base {} --root {}{store_flag} --phase before",
        shell_arg(gap_id),
        shell_arg(base),
        shell_arg(root_display)
    )
}

/// The documented repair start for one attempt subject. A seam-bound attempt
/// restarts with `--seam-id`; a gap-bound one (`gap_base` is its recorded diff
/// base) restarts with `--gap-id --base`, so recovery text never names a
/// `--seam-id` the Rust seam inventory cannot resolve for a TypeScript gap.
/// The one spelling owner for status, recovery and after-phase narration.
pub(crate) fn repair_start_command(
    root_display: &str,
    store_flag: &str,
    subject: &str,
    gap_base: Option<&str>,
) -> String {
    match gap_base {
        // A recorded binding whose subject is not a canonical gap id (a
        // forged or damaged manifest) gets a neutral route, never a
        // `--gap-id` start for a foreign subject.
        Some(base) if !is_gap_bound_subject(subject) || base.trim().is_empty() => {
            // `ripr check` has no `--store` arm, so the flag is not carried.
            format!("ripr check --root {}", shell_arg(root_display))
        }
        Some(base) => gap_bound_start_command(root_display, store_flag, subject, base),
        None => format!(
            "ripr agent repair --root {}{store_flag} --seam-id {} --phase before",
            shell_arg(root_display),
            shell_arg(subject)
        ),
    }
}

#[cfg(test)]
mod tests;
