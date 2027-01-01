//! Production producer for the compact repair-card handoff (RIPR-SPEC-0194,
//! #4667): `ripr agent card` assembles the same typed authorities the packet
//! and editor surfaces consume — seam inventory, repair-packet eligibility,
//! the check finding set and its witness, the recommended-test/edit-cage
//! derivation, the repair-attempt inventory, and the typed command catalog —
//! into one bounded [`RepairCardV1`]. Nothing is re-derived and no
//! classification vocabulary is invented here.
//!
//! The complete canonical packet stays behind the card's explicit
//! `canonical_packet` detail route (`ripr agent packet --seam-id ... --json`);
//! the packet render is unchanged and remains the compatibility path.
//!
//! #5007 (RIPR-SPEC-0202): producer failures are split at their origin into
//! [`AgentCardError::Refusal`] — a deliberate named refusal the CLI types
//! into the versioned `agent_card_refusal` envelope (exit code 3) — and
//! [`AgentCardError::Operational`] — a could-not-complete that stays exit 2.
//! The human prose is unchanged in both cases; only the machine state is new.

use std::path::Path;

use crate::agent::artifact::git_output;
use crate::agent::command_specs::{AgentArtifactRoute, agent_inspection_command_spec};
use crate::agent::loop_commands::{bound_root, shell_arg};
use crate::analysis::ClassifiedSeam;
use crate::analysis::RepoSeam;
use crate::analysis::repair_route::{
    RepairRouteReadiness, RepairTargetSelection, collection_contents_check_suggestion,
    repair_packet_eligibility,
};
use crate::config::RiprConfig;
use crate::domain::{
    AgentCardRefusalKind, CanonicalItemId, CardCurrentnessGoal, CommandSpec, DiagnosticWitness,
    EditCageGoal, FindingCanonicalGap, FixInstructionIdentityContext, FixInstructionState,
    FixInstructionSummary, FocusedExecutionGoal, InstructionSnapshotCurrentness,
    MutationConfirmationGoal, RepairCardBudget, RepairCardDetailFamily, RepairCardDetailState,
    RepairCardDoneWhen, RepairCardSnapshot, RepairCardSnapshotCurrentness, RepairCardSubject,
    RepairCardV1, StaticMovementGoal, repair_card_route_exposable,
};
use crate::output::agent_seam_packets::{
    EDIT_CAGE_PRODUCTION_STATEMENT, EDIT_CAGE_TERMINALITY_WARNING, PacketCommandContext,
    TASK_WRITE_TARGETED_TEST, inline_test_module_edit_statement, recommended_inline_test_module,
    recommended_test_for, render_agent_seam_packet_json_with_context,
    suggested_assertion_for_classified_seam, task_for,
};
use crate::output::path::display_path;
use crate::repair_card_budget::RepairCardDetailSource;

use super::repair_attempt::{
    RepairAttemptInventoryEntry, RepairAttemptManifest, inventory_repair_attempts,
};
use super::repair_card::{RepairCardInput, build_repair_card};
use super::{
    CheckInput, check_workspace_with_config_typed, check_workspace_worktree_with_config_typed,
};

/// Producer failure of the `ripr agent card` handoff, split into the two
/// machine states an orchestrator branches on (#5007, RIPR-SPEC-0202):
/// a deliberate named refusal (exit code 3; the CLI renders the versioned
/// typed envelope naming the kind and the remedy) and an operational
/// could-not-complete (exit code 2; human prose only, retrying differently
/// is appropriate). The human message is the non-authority rendering in both
/// cases: the kind is the contract, the prose stays free to change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AgentCardError {
    /// A deliberate named refusal: the command ran to a blocking answer.
    Refusal {
        /// The typed refusal kind; the envelope's `error.kind` wire spelling.
        kind: AgentCardRefusalKind,
        /// The exact human prose this refusal rendered before typing, kept
        /// verbatim so stderr stays unchanged for humans.
        message: String,
    },
    /// The command could not complete (operational, usage, or internal).
    Operational(String),
}

impl AgentCardError {
    /// A deliberate named refusal with the typed kind the CLI envelope pins.
    pub(crate) fn refusal(kind: AgentCardRefusalKind, message: String) -> Self {
        Self::Refusal { kind, message }
    }

    fn witness_unavailable(message: String) -> Self {
        Self::refusal(AgentCardRefusalKind::WitnessUnavailable, message)
    }

    fn identity_unnameable(message: String) -> Self {
        Self::refusal(AgentCardRefusalKind::IdentityUnnameable, message)
    }

    fn budget_overflow(message: String) -> Self {
        Self::refusal(AgentCardRefusalKind::BudgetOverflow, message)
    }

    pub(crate) fn operational(message: String) -> Self {
        Self::Operational(message)
    }

    /// The human-readable message, reported on stderr unchanged.
    fn message(&self) -> &str {
        match self {
            Self::Refusal { message, .. } | Self::Operational(message) => message,
        }
    }
}

impl std::fmt::Display for AgentCardError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.message())
    }
}

impl From<AgentCardError> for String {
    fn from(error: AgentCardError) -> Self {
        error.to_string()
    }
}

/// Producer-gathered facts for one seam's repair card. The pure assembly
/// [`assemble_repair_card`] takes these directly so the projection contract is
/// unit-testable without git or analysis IO; [`repair_card_for_entry`] gathers
/// them from the live authorities.
pub(crate) struct SeamCardFacts<'a> {
    pub(crate) entry: &'a ClassifiedSeam,
    /// The witness of the check finding that names this seam's canonical gap,
    /// when one exists in the current analysis.
    pub(crate) witness: Option<&'a DiagnosticWitness>,
    /// The finding ID the witness was projected from (the `ripr explain`
    /// route names it).
    pub(crate) finding_id: Option<&'a str>,
    /// The canonical gap id of the bound finding, exactly as `ripr check`,
    /// `ripr_list_gaps` and `ripr_get_gap` print it. The card reports this id
    /// and never re-mints one from the seam: a finding can key its id from
    /// text the seam does not carry (a whole changed line), so only the
    /// bound finding's own id is byte-equal across surfaces (#8638). `None`
    /// when no finding binds the seam.
    pub(crate) finding_gap_id: Option<&'a str>,
    /// Whether the bound finding is a new function no workspace code calls
    /// (`is_unreferenced_no_static_path`, #14919). Its fix site is the new
    /// test the seam packet proposes, which a check witness never names, so
    /// the seam's own repair-packet flip is the card's instruction authority
    /// for it (#15926), as it is for `ripr check` and `ripr repair`.
    pub(crate) unreferenced_new_function: bool,
    /// The latest recorded repair attempt for this seam, when one exists.
    pub(crate) attempt: Option<&'a RepairAttemptManifest>,
    /// The rendered complete canonical packet envelope this card routes to.
    pub(crate) packet_json: &'a str,
    pub(crate) repository_head: &'a str,
    pub(crate) workspace_identity: &'a str,
    /// Producer-observed working-tree currentness for the files this card's
    /// evidence binds: `Current` on a clean scope, `AcceptedDirtyDraft` when
    /// an uncommitted change touches them. Both currentness axes project this
    /// fact verbatim; the assembly never mints an unchecked `current` claim.
    pub(crate) currentness: RepairCardSnapshotCurrentness,
    /// The typed inspection route (`ripr agent packet ... --json`) offered as
    /// the card's one next action when the route gate is open.
    pub(crate) next_command: Option<CommandSpec>,
    /// The explicit diff base the bound findings were analyzed against, when
    /// the caller named one (#16981). The `ripr explain` and `ripr check`
    /// detail routes carry it as `--base`, so a pasted route replays that
    /// analysis instead of resolving a default base the checkout may not
    /// have. `None` (a default-base analysis) keeps the short routes. Routes
    /// never enter card identity (#4666).
    pub(crate) analysis_base: Option<&'a str>,
}

/// Capture before resolving ids, configuration or findings. Keep the result
/// until a card is available so unrelated refusals retain their own cause.
pub(crate) fn card_analysis_head(root: &Path) -> Result<String, String> {
    let head = git_output(root, &["rev-parse", "--verify", "HEAD"])?;
    Ok(head.trim().to_string())
}

/// Both the card's bound revision and the final live revision must match
/// the start of this analysis. Dirty evidence has its own separate policy.
pub(crate) fn verify_card_head(root: &Path, start: &str, bound: &str) -> Result<(), String> {
    if start != bound || start != card_analysis_head(root)? {
        return Err("HEAD changed during repair card analysis".to_string());
    }
    Ok(())
}

/// Gather the live authorities for one classified seam and assemble its card.
///
/// `base` is the diff base the caller was given (`ripr repair --base`), used
/// for the witness pass; `None` resolves the repository's default base. A
/// base that does not resolve binds no witness; it is never replaced by the
/// default base.
pub(crate) fn repair_card_for_entry(
    entry: &ClassifiedSeam,
    root: &Path,
    config: &RiprConfig,
    candidate_seams: &[ClassifiedSeam],
    base: Option<&str>,
) -> Result<RepairCardV1, AgentCardError> {
    let eligibility = repair_packet_eligibility(entry);
    let currentness =
        evidence_tree_currentness(root, entry).map_err(AgentCardError::operational)?;
    let witness_pack = witness_for_seam(
        root,
        config,
        entry,
        eligibility.readiness.canonical_gap_id.as_deref(),
        candidate_seams,
        currentness == RepairCardSnapshotCurrentness::AcceptedDirtyDraft,
        base,
    )
    .map_err(AgentCardError::witness_unavailable)?;
    let SeamWitnessBinding {
        witness: witness_pack,
        finding_gap_id,
        unreferenced_new_function,
    } = witness_pack;
    let (finding_id, witness) = match witness_pack {
        Some((id, witness)) => (Some(id), Some(witness)),
        None => (None, None),
    };
    let repository_head = git_output(root, &["rev-parse", "HEAD"])
        .map_err(|error| {
            AgentCardError::operational(format!(
                "agent card could not resolve the repository head: {error}"
            ))
        })?
        .trim()
        .to_string();
    let seam_id = entry.seam.id().as_str().to_string();
    // #5007: an unnameable portable identity is a deliberate named refusal
    // (the remedy is the full packet route), not an operational failure. The
    // CLI prints this refusal to a user who may paste it from any directory,
    // so its packet route binds the selected root (#3999).
    let workspace_identity = workspace_identity_naming_route(
        entry,
        &eligibility.readiness,
        &bound_packet_command(root, &seam_id),
    )
    .map_err(AgentCardError::identity_unnameable)?;
    let attempt = latest_attempt_for_seam(root, &seam_id).map_err(AgentCardError::operational)?;
    let packet_json = card_packet_json(entry);
    // The typed args stay portable (`--root .`); only the display a CLI user
    // pastes binds the selected root (#3999). Display never enters identity.
    let next_command = agent_inspection_command_spec(
        AgentArtifactRoute::Packet,
        &bound_root(&root.to_string_lossy()),
        &seam_id,
    );

    assemble_repair_card(&SeamCardFacts {
        entry,
        witness: witness.as_ref(),
        finding_id: finding_id.as_deref(),
        finding_gap_id: finding_gap_id.as_deref(),
        unreferenced_new_function,
        attempt: attempt.as_ref(),
        packet_json: &packet_json,
        repository_head: &repository_head,
        workspace_identity: &workspace_identity,
        currentness,
        next_command: Some(next_command),
        // The witness pass above analyzes the requested base (`None` is the
        // default base), so the detail routes replay that same comparison.
        analysis_base: base,
    })
}

/// Render the canonical-packet envelope whose bytes feed the card's
/// `canonical_packet` content digest. The content-bound render always uses
/// the portable root (`.`), never the bound checkout spelling: the packet's
/// `next`-block command strings embed that root, and `detail_digest` /
/// `complete_evidence_digest` are load-bearing identity — equivalent roots
/// must hash identically (RIPR-SPEC-0192 authority 4; the #3166
/// equivalent-roots acceptance). The human-facing packet command keeps
/// binding the concrete root (#4000's display contract is untouched:
/// display is presentation and never enters identity).
pub(crate) fn card_packet_json(entry: &ClassifiedSeam) -> String {
    render_agent_seam_packet_json_with_context(
        entry,
        PacketCommandContext::Standalone { root: "." },
    )
}

/// One bounded dirty-state probe over the files this card's evidence binds:
/// the seam file (the forbidden edit surface), every related-test file (the
/// related-test-candidates evidence family binds them all), and, when the
/// packet task is the targeted-test task, the recommended test file (the
/// allowed edit surface). Any uncommitted change in that scope — tracked
/// modification, untracked draft, or ignored edit, all of which the analysis
/// reads from working-tree bytes while `snapshot.repository_head` names the
/// committed head — projects `AcceptedDirtyDraft`. A clean scope projects
/// `Current`. A probe failure fails closed: the gather errors, no card is
/// minted, and no unchecked `current` claim escapes.
pub(crate) fn evidence_tree_currentness(
    root: &Path,
    entry: &ClassifiedSeam,
) -> Result<RepairCardSnapshotCurrentness, String> {
    Ok(evidence_tree_currentness_batch(root, &[entry])?.remove(0))
}

/// Upper bound on pathspecs per `git status` child: a binding set with
/// thousands of evidence paths chunks into several children instead of
/// growing one argv without bound.
const CURRENTNESS_PROBE_PATHS_PER_CHILD: usize = 180;

/// Command-line budget per `git status` child, in UTF-16 units of pathspec
/// text: the count bound alone does not bound argv length, and Windows
/// command lines end near 32k units once the executable, flags and quoting
/// join the line. A single path longer than the whole budget still goes
/// through alone (git fails it on its own merits; it cannot be split).
const CURRENTNESS_PROBE_PATH_BUDGET_UTF16_UNITS: usize = 24_000;

/// #7292 test seam: children spawned by the batched currentness probe.
#[cfg(test)]
pub(crate) static CURRENTNESS_PROBE_CHILDREN: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

/// One working-tree probe for MANY seams: every binding's evidence scope
/// shares one (chunked) `git status --porcelain --ignored` child instead of
/// one child per seam. The MCP refresh binds card producers through this
/// authority after its analysis, and ce154a67c made those bindings actually
/// match — which turned the previously dead per-seam probe live on exactly
/// the refresh path: one mid-corpus refresh paid twenty sequential `git
/// status` children for twenty bound seams (#7292). The per-entry outcome is
/// the single-entry probe's own: the entry's scope is dirty exactly when the
/// status reports any of that entry's paths, so the batch keeps the
/// single-entry contract while paying a fraction of the children.
pub(crate) fn evidence_tree_currentness_batch(
    root: &Path,
    entries: &[&ClassifiedSeam],
) -> Result<Vec<RepairCardSnapshotCurrentness>, String> {
    if entries.is_empty() {
        return Ok(Vec::new());
    }
    let probe_paths: Vec<Vec<std::path::PathBuf>> = entries
        .iter()
        .map(|entry| evidence_probe_paths(entry))
        .collect();
    // The union of every entry's evidence paths, deduplicated: one status
    // child answers for all of them, and each entry reads only its own
    // paths back out of the record set. The pathspec keeps each path's own
    // spelling — a literal backslash in a filename is real data, not a
    // separator — and normalization happens only for record comparison.
    let mut union: Vec<String> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for paths in &probe_paths {
        for path in paths {
            if seen.insert(path.to_string_lossy().into_owned()) {
                union.push(path.to_string_lossy().into_owned());
            }
        }
    }
    let mut dirty: std::collections::HashSet<String> = std::collections::HashSet::new();
    for chunk in currentness_probe_chunks(&union) {
        probe_paths_dirty(root, &chunk, &mut dirty)?;
    }
    let scope_is_dirty = |paths: &[std::path::PathBuf]| {
        paths.iter().any(|path| {
            let spelling = currentness_comparison_key(&path.to_string_lossy());
            dirty.contains(&spelling)
        })
    };
    Ok(probe_paths
        .into_iter()
        .map(|paths| {
            if scope_is_dirty(&paths) {
                RepairCardSnapshotCurrentness::AcceptedDirtyDraft
            } else {
                RepairCardSnapshotCurrentness::Current
            }
        })
        .collect())
}

/// Split the union pathspec list into per-child argument lists bounded by
/// both count and command-line length: Windows child command lines end near
/// 32k UTF-16 units, so a fixed path count is not enough when evidence
/// paths are long.
fn currentness_probe_chunks(union: &[String]) -> Vec<Vec<String>> {
    let mut chunks = Vec::new();
    let mut chunk: Vec<String> = Vec::new();
    let mut units = 0usize;
    for path in union {
        let path_units = path.encode_utf16().count() + 1;
        let over_count = chunk.len() >= CURRENTNESS_PROBE_PATHS_PER_CHILD;
        let over_length = units + path_units > CURRENTNESS_PROBE_PATH_BUDGET_UTF16_UNITS;
        if !chunk.is_empty() && (over_count || over_length) {
            chunks.push(std::mem::take(&mut chunk));
            units = 0;
        }
        units += path_units;
        chunk.push(path.clone());
    }
    if !chunk.is_empty() {
        chunks.push(chunk);
    }
    chunks
}

/// Run one `git status --porcelain -z --ignored` over `paths` and record
/// every reported path as dirty. The `-z` form never quotes paths, and a
/// renamed or copied entry carries the original path as one more NUL field;
/// both spellings are evidence scope.
fn probe_paths_dirty(
    root: &Path,
    paths: &[String],
    dirty: &mut std::collections::HashSet<String>,
) -> Result<(), String> {
    let mut args: Vec<String> = vec![
        // Evidence filenames are literal paths, never patterns: a seam file
        // named `foo*bar.rs` must not glob-match unrelated files.
        "--literal-pathspecs".to_string(),
        "status".to_string(),
        "--porcelain".to_string(),
        "-z".to_string(),
        "--ignored".to_string(),
        "--".to_string(),
    ];
    args.extend(paths.iter().cloned());
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    #[cfg(test)]
    CURRENTNESS_PROBE_CHILDREN.fetch_add(1, std::sync::atomic::Ordering::Release);
    let output = git_output(root, &arg_refs)
        .map_err(|error| format!("agent card could not probe the working-tree state: {error}"))?;
    // A truncated -z stream would silently lose the tail records and read
    // dirty scopes clean, so a nonempty body that does not end on the record
    // terminator fails closed instead.
    if !output.is_empty() && !output.ends_with('\0') {
        return Err(
            "agent card could not probe the working-tree state: git status output was truncated"
                .to_string(),
        );
    }
    let mut records = output
        .split('\0')
        .filter(|record| !record.is_empty())
        .peekable();
    while let Some(record) = records.next() {
        // Porcelain v1: two status columns, one space, then the path. The
        // first column is a space for unstaged-only changes, so the record
        // splits on its columns, never on the first space.
        let bytes = record.as_bytes();
        if bytes.len() < 4 || bytes[2] != b' ' {
            continue;
        }
        let status = &record[..2];
        let path = &record[3..];
        dirty.insert(currentness_comparison_key(path));
        if status.contains('R') || status.contains('C') {
            // The rename's other path arrives as the next NUL field, unquoted
            // and unconditional in the -z format; a missing field means a
            // truncated stream, which the terminator guard above already
            // refused.
            if let Some(original) = records.next() {
                dirty.insert(currentness_comparison_key(original));
            }
        }
    }
    Ok(())
}

/// Compare a git record path and an evidence spelling in one namespace. On
/// Windows the seam spelling and git's record spelling may disagree about
/// separators, so both sides normalize; on Unix a backslash is a filename
/// byte and two spellings that differ are different files.
fn currentness_comparison_key(path: &str) -> String {
    if cfg!(windows) {
        path.replace('\\', "/")
    } else {
        path.to_string()
    }
}

/// The probe pathspecs in their filesystem spelling. `display_path` is a
/// presentation renderer (it percent-encodes `%` and rewrites separators);
/// feeding a display spelling to git would probe a path that does not exist
/// and silently read a dirty scope as clean.
pub(crate) fn evidence_probe_paths(entry: &ClassifiedSeam) -> Vec<std::path::PathBuf> {
    let mut paths: Vec<std::path::PathBuf> = vec![entry.seam.file().to_path_buf()];
    for related in &entry.evidence.related_tests {
        if !paths.contains(&related.file) {
            paths.push(related.file.clone());
        }
    }
    if task_for(entry) == TASK_WRITE_TARGETED_TEST {
        let recommended = recommended_test_for(entry);
        if recommended.file != "not_applicable" {
            // The recommendation carries rendered path text (`display_path`);
            // the probe compares native spellings, so undo the stable-path
            // encoding instead of probing a `%25` spelling (#15240).
            let recommended_path = crate::analysis::decode_stable_path_text(&recommended.file);
            if !paths.contains(&recommended_path) {
                paths.push(recommended_path);
            }
        }
    }
    paths
}

/// The seam producer's assertion shape for a card: the classified seam's
/// suggestion, else (#12711) the pushed collection's contents check the stub
/// writes.
fn seam_suggested_assertion(
    entry: &ClassifiedSeam,
    readiness: &RepairRouteReadiness,
) -> Option<String> {
    suggested_assertion_for_classified_seam(entry)
        .or_else(|| collection_contents_check_suggestion(entry, readiness))
}

/// The witness's first missing discriminator in the card's `exact_blocker`
/// spelling (`value: reason`).
fn witness_exact_blocker(witness: Option<&DiagnosticWitness>) -> Option<String> {
    witness
        .and_then(|witness| witness.missing_discriminators.first())
        .map(discriminator_blocker)
}

fn discriminator_blocker(fact: &crate::domain::MissingDiscriminatorFact) -> String {
    format!("{}: {}", fact.value, fact.reason)
}

/// The missing discriminator a card names. The check finding can hold none
/// while the seam's packet is ready on the seam's own fact, for example when a
/// second condition follows in the same function (#21859); the packet's fact
/// then stands in, so a ready card never says that none was found.
fn card_exact_blocker(
    entry: &ClassifiedSeam,
    readiness: &RepairRouteReadiness,
    witness: Option<&DiagnosticWitness>,
) -> Option<String> {
    witness_exact_blocker(witness).or_else(|| {
        (witness.is_some() && readiness.is_repair_ready())
            .then(|| entry.evidence.missing_discriminators.first())
            .flatten()
            .map(discriminator_blocker)
    })
}

/// Drop the witness limits the seam packet answers (#21859), and with the
/// missing-discriminator limit gone, the `static_limitation` it caused. Every
/// other limit, and the state it causes, stays.
fn lift_answered_limits(
    instruction: &mut FixInstructionSummary,
    limitations: &mut Vec<String>,
    names_discriminator: bool,
    names_assertion: bool,
) {
    for (answered, kind, detail) in [
        (
            names_discriminator,
            "missing_discriminator_unavailable",
            crate::domain::WITNESS_LIMIT_NO_DISCRIMINATOR,
        ),
        (
            names_assertion,
            "suggested_assertion_unavailable",
            crate::domain::WITNESS_LIMIT_NO_ASSERTION,
        ),
    ] {
        if answered {
            instruction.limitation_kinds.retain(|held| held != kind);
            limitations.retain(|held| held != detail);
        }
    }
    let other_limit = instruction
        .limitation_kinds
        .iter()
        .any(|kind| kind.contains("missing_discriminator") || kind.contains("static_limit"));
    if names_discriminator
        && instruction.state == FixInstructionState::StaticLimitation
        && instruction.has_fix_site
        && !other_limit
    {
        instruction.state = FixInstructionState::FixSiteReady;
    }
}

/// The test goal a repair card states for one seam: its witness-derived
/// `exact_blocker` and `assertion_goal_detail`, before any edit-cage refusal
/// replaces the blocker. `ripr_prepare_repair` reads this same pair so a ready
/// packet and the card never name two different goals for one item.
pub(crate) struct CardTestGoal {
    pub(crate) missing_discriminator: Option<String>,
    pub(crate) suggested_assertion: Option<String>,
}

pub(crate) fn card_test_goal(
    entry: &ClassifiedSeam,
    witness: Option<&DiagnosticWitness>,
) -> CardTestGoal {
    let readiness = repair_packet_eligibility(entry).readiness;
    CardTestGoal {
        missing_discriminator: card_exact_blocker(entry, &readiness, witness),
        suggested_assertion: witness
            .and_then(|witness| witness.suggested_assertion.clone())
            .or_else(|| seam_suggested_assertion(entry, &readiness)),
    }
}

/// Assemble one [`RepairCardV1`] from producer-owned facts. Pure projection:
/// every field names the authority it was copied from, the route gate stays
/// fail-closed, and the complete packet rides behind its detail reference.
/// Builder, route-gate, and budget refusals surface as the
/// [`AgentCardRefusalKind::BudgetOverflow`] refusal kind; detail-source
/// serialization failures stay operational (#5007).
pub(crate) fn assemble_repair_card(
    facts: &SeamCardFacts<'_>,
) -> Result<RepairCardV1, AgentCardError> {
    let entry = facts.entry;
    let eligibility = repair_packet_eligibility(entry);
    let readiness = &eligibility.readiness;
    // The check finding's witness carries no assertion template, but the seam
    // packet (and `ripr pilot`, hover and the editor actions) name one through
    // the shared seam producer. The card reads that same producer so a repair
    // that prints an assertion shape never also says there is none.
    let seam_assertion = seam_suggested_assertion(entry, readiness);
    // #15926: a new function no workspace code calls has no related test, so
    // its check witness names no fix site and reads as limited. Its fix site
    // is the new test file the seam packet proposes; when the seam passes
    // the shared repair-packet flip (the gate `ripr check`'s repair line,
    // bare `ripr repair` and the editor action consume), the card agrees.
    let mut instruction = if facts.unreferenced_new_function && eligibility.ineligibility.is_none()
    {
        FixInstructionSummary {
            state: FixInstructionState::FixSiteReady,
            has_fix_site: true,
            has_suggested_assertion: false,
            limitation_kinds: Vec::new(),
            instruction_semantic_id: None,
            instruction_instance_id: None,
        }
    } else {
        facts
            .witness
            .map(FixInstructionSummary::from_witness)
            .unwrap_or_else(FixInstructionSummary::unavailable)
    };
    instruction.has_suggested_assertion |= seam_assertion.is_some();
    let mut limitations: Vec<String> = facts
        .witness
        .map(|witness| {
            witness
                .limitations
                .iter()
                .map(|limitation| limitation.detail.trim())
                .filter(|detail| !detail.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    lift_answered_limits(
        &mut instruction,
        &mut limitations,
        eligibility.eligible() && card_exact_blocker(entry, readiness, facts.witness).is_some(),
        seam_assertion.is_some(),
    );
    attach_fix_instruction_identities(&mut instruction, facts);

    // Edit cage: the exact derivation the seam packet states (#4330), so the
    // card cannot promise a different edit surface than the attempt enforces.
    let actionable = task_for(entry) == TASK_WRITE_TARGETED_TEST;
    let recommended = recommended_test_for(entry);
    // Admission is a ceiling on a statically ready route. A seam already
    // blocked by missing/static evidence has no edit to admit; retain that
    // more relevant diagnosis instead of replacing it with a cage error.
    let edit_cage_refusal = if readiness.is_repair_ready() {
        // The card has no workspace root. A manifest-declared test target
        // is admitted on the producer's recorded answer (#15910); the
        // attempt's own gate reads the manifest before it builds a cage.
        // The projection spells the file as stable path text and the cage
        // asks about the decoded native name, so decode before comparing.
        let declared = crate::output::agent_seam_packets::declared_test_target_file(entry)
            .map(|file| crate::analysis::decode_stable_path_text(&file));
        super::repair_attempt::edit_cage_policy_from_packet_with(
            facts.packet_json,
            entry.seam.id().as_str(),
            &|path| declared.as_deref() == Some(Path::new(path)),
        )
        .err()
    } else {
        None
    };
    let production_file = display_path(entry.seam.file());
    let allowed_files: Vec<String> = if actionable && recommended.file != "not_applicable" {
        vec![recommended.file.clone()]
    } else {
        Vec::new()
    };
    let forbidden_files: Vec<String> = if allowed_files
        .first()
        .is_some_and(|allowed| allowed == &production_file)
    {
        Vec::new()
    } else {
        vec![production_file]
    };

    let done_when = RepairCardDoneWhen {
        static_movement: StaticMovementGoal::ClosedBySelectedRoute,
        focused_test_execution: if actionable {
            FocusedExecutionGoal::VerifiedPass
        } else {
            FocusedExecutionGoal::ExplicitlyNotRun
        },
        edit_cage: EditCageGoal::Compliant,
        mutation_confirmation: MutationConfirmationGoal::NotRequested,
        // Both currentness axes name the one producer-observed tree fact; a
        // dirty evidence scope stays an accepted dirty draft, never a silent
        // `current` (#5008).
        currentness: match facts.currentness {
            RepairCardSnapshotCurrentness::Current => CardCurrentnessGoal::Current,
            RepairCardSnapshotCurrentness::AcceptedDirtyDraft => {
                CardCurrentnessGoal::AcceptedDirtyDraft
            }
        },
    };
    let mut stop_conditions = vec![EDIT_CAGE_PRODUCTION_STATEMENT.to_string()];
    if !allowed_files.is_empty() {
        stop_conditions.push(format!(
            "{EDIT_CAGE_TERMINALITY_WARNING} (allowed: {})",
            allowed_files.join(", ")
        ));
    }
    // A production file is allowed only as its inline test module (#5210);
    // the card states that confinement in the packet's own words, so a
    // compact handoff never reads as file-level permission.
    if actionable && let Some(module) = recommended_inline_test_module(entry, &recommended.file) {
        stop_conditions.push(inline_test_module_edit_statement(&recommended.file, module));
    }

    let expression = facts
        .witness
        .map(|witness| witness.changed_expression.trim())
        .filter(|expression| !expression.is_empty())
        .unwrap_or_else(|| entry.seam.expression());
    let exact_blocker = card_exact_blocker(entry, readiness, facts.witness);
    let has_observer_setup = facts
        .witness
        .is_some_and(|witness| witness.expected_sink.is_some());
    let assertion_goal_detail = facts
        .witness
        .and_then(|witness| witness.suggested_assertion.clone())
        .or(seam_assertion);
    // The card never presents a runnable route the shared instruction
    // vocabulary and repair-route readiness gate would not expose.
    let route_exposed = eligibility.eligible()
        && edit_cage_refusal.is_none()
        && repair_card_route_exposable(instruction.state, readiness.is_repair_ready());
    let next_command = if route_exposed {
        facts.next_command.as_ref()
    } else {
        None
    };

    let seam_id = entry.seam.id().as_str().to_string();
    let packet_route = format!("ripr agent packet --seam-id {} --json", shell_arg(&seam_id));
    let detail_sources = detail_sources_for(facts, &packet_route, &done_when)
        .map_err(AgentCardError::operational)?;

    let budget = RepairCardBudget::default();
    let changed_behavior = card_expression_summary(expression, &seam_id, &detail_sources, &budget)
        .map_err(AgentCardError::operational)?;

    // #5007: a builder, route-gate, or budget refusal is a deliberate named
    // refusal (the remedy is the canonical packet route), never an internal
    // error; the builder's prose travels verbatim as the human rendering.
    build_repair_card(&RepairCardInput {
        snapshot: RepairCardSnapshot {
            workspace_identity: facts.workspace_identity.to_string(),
            repository_head: facts.repository_head.to_string(),
            currentness: facts.currentness,
        },
        subject: RepairCardSubject {
            seam_id,
            // #8638: the card reports the bound finding's own canonical gap
            // id, the readable id `ripr check`, `ripr_list_gaps` and
            // `ripr_get_gap` use. It is never re-minted from the seam (a
            // finding can key its id from a whole changed line the seam does
            // not carry), and fails closed to null when no finding binds the
            // seam. The seam-side content hash stays the internal join key
            // and rides additively under its own name.
            canonical_gap_id: facts.finding_gap_id.map(str::to_string),
            seam_content_gap_id: readiness.canonical_gap_id.clone(),
            finding_id: facts.finding_id.map(str::to_string),
        },
        instruction: &instruction,
        readiness,
        changed_behavior,
        exact_blocker,
        has_observer_setup,
        assertion_goal_detail,
        candidate_value: None,
        packet_eligible: eligibility.eligible(),
        edit_cage_refusal,
        next_command,
        packet_route,
        allowed_files,
        forbidden_files,
        done_when,
        stop_conditions,
        selected_basis: None,
        rejected_alternatives: Vec::new(),
        attempt: facts.attempt,
        limitations,
        detail_sources,
        budget,
    })
    .map_err(AgentCardError::budget_overflow)
}

fn attach_fix_instruction_identities(
    instruction: &mut FixInstructionSummary,
    facts: &SeamCardFacts<'_>,
) {
    let canonical_item = facts
        .finding_gap_id
        .and_then(|gap_id| CanonicalItemId::from_canonical_gap_id(gap_id).ok());
    let snapshot_currentness = match facts.currentness {
        RepairCardSnapshotCurrentness::Current => InstructionSnapshotCurrentness::Current,
        RepairCardSnapshotCurrentness::AcceptedDirtyDraft => {
            InstructionSnapshotCurrentness::AcceptedDirtyDraft
        }
    };
    let context = FixInstructionIdentityContext {
        canonical_item: canonical_item.as_ref(),
        workspace_identity: Some(facts.workspace_identity),
        repository_head: Some(facts.repository_head),
        snapshot_currentness: Some(snapshot_currentness),
        witness: facts.witness,
    };
    instruction.attach_identities(&context);
}

/// The packet queue may omit the selected seam even when the inventory names it.
fn packet_for_seam<'a>(
    content: &'a serde_json::Value,
    seam_id: &str,
) -> Option<&'a serde_json::Value> {
    content
        .get("packets")?
        .as_array()?
        .iter()
        .find(|packet| packet.get("seam_id").and_then(serde_json::Value::as_str) == Some(seam_id))
}

/// Refer oversized prose to a detail route only when the packet actually carries
/// the exact expression for this seam. Otherwise the card budget refuses it.
fn card_expression_summary(
    expression: &str,
    seam_id: &str,
    sources: &[RepairCardDetailSource],
    budget: &RepairCardBudget,
) -> Result<String, String> {
    let wire_bytes = serde_json::to_string(expression)
        .map_err(|error| error.to_string())?
        .len();
    if wire_bytes > budget.max_inline_detail_bytes
        && sources.iter().any(|source| {
            source.family == RepairCardDetailFamily::CanonicalPacket
                && source.state == RepairCardDetailState::Current
                && packet_for_seam(&source.content, seam_id)
                    .and_then(|packet| packet["changed_expression"].as_str())
                    == Some(expression)
        })
    {
        return Ok("See changed_expression in the canonical packet for this seam.".to_string());
    }
    Ok(expression.to_string())
}

/// Every load-bearing evidence family rides behind a typed reference. The
/// canonical packet and the static-movement axis name the packet route; the
/// witness-derived families name the `ripr explain` route for the same
/// finding; families with no producer on this surface record an exact
/// unavailable reason instead of inventing content.
fn detail_sources_for(
    facts: &SeamCardFacts<'_>,
    packet_route: &str,
    done_when: &RepairCardDoneWhen,
) -> Result<Vec<RepairCardDetailSource>, String> {
    let packet_content: serde_json::Value =
        serde_json::from_str(facts.packet_json).map_err(|error| {
            format!("agent card could not bind the canonical packet content: {error}")
        })?;
    // The packet envelope honors the shared queue policy: a seam the queue
    // does not surface renders with no matching entry in `packets`. Crediting
    // the card with a current packet route for a seam the packet itself omits
    // would overstate the evidence, so the family records an exact unavailable
    // reason instead (fail-closed, like every other omitted family).
    let mut sources = Vec::new();
    if packet_for_seam(&packet_content, facts.entry.seam.id().as_str()).is_some() {
        sources.push(RepairCardDetailSource::current(
            RepairCardDetailFamily::CanonicalPacket,
            packet_route,
            packet_content,
        ));
    } else {
        sources.push(RepairCardDetailSource::unavailable(
            RepairCardDetailFamily::CanonicalPacket,
            "the canonical packet does not surface this seam under the current packet queue policy",
        ));
    }
    match (facts.witness, facts.finding_id) {
        (Some(witness), Some(finding_id)) => {
            // #16981: an explicit analysis base rides the routes, quoted like
            // every printed drill-in (`navigation_args`), so the route replays
            // the analysis the card was bound from.
            let base_arg = facts
                .analysis_base
                .map(|base| format!(" --base {}", shell_arg(base)))
                .unwrap_or_default();
            // A finding id embeds the raw file path, so a path with a space,
            // apostrophe or `;` must stay one argument when pasted.
            let explain_route = format!("ripr explain{base_arg} {}", shell_arg(finding_id));
            let check_route = format!("ripr check{base_arg} --json");
            sources.push(RepairCardDetailSource::current(
                RepairCardDetailFamily::FixInstruction,
                &explain_route,
                serde_json::to_value(witness)
                    .map_err(|error| format!("agent card witness content failed: {error}"))?,
            ));
            sources.push(RepairCardDetailSource::current(
                RepairCardDetailFamily::WitnessStageEvidence,
                &check_route,
                serde_json::to_value(&facts.entry.evidence).map_err(|error| {
                    format!("agent card stage-evidence content failed: {error}")
                })?,
            ));
            sources.push(RepairCardDetailSource::current(
                RepairCardDetailFamily::LimitationDetail,
                &explain_route,
                serde_json::to_value(&witness.limitations)
                    .map_err(|error| format!("agent card limitation content failed: {error}"))?,
            ));
        }
        _ => {
            let reason = "no witness-producing finding names this seam in the current analysis";
            sources.push(RepairCardDetailSource::unavailable(
                RepairCardDetailFamily::FixInstruction,
                reason,
            ));
            sources.push(RepairCardDetailSource::unavailable(
                RepairCardDetailFamily::WitnessStageEvidence,
                reason,
            ));
            sources.push(RepairCardDetailSource::unavailable(
                RepairCardDetailFamily::LimitationDetail,
                reason,
            ));
        }
    }
    sources.push(RepairCardDetailSource::current(
        RepairCardDetailFamily::RelatedTestCandidates,
        packet_route,
        serde_json::to_value(&facts.entry.evidence.related_tests)
            .map_err(|error| format!("agent card related-test content failed: {error}"))?,
    ));
    sources.push(RepairCardDetailSource::current(
        RepairCardDetailFamily::StaticMovement,
        packet_route,
        serde_json::to_value(done_when)
            .map_err(|error| format!("agent card done-when content failed: {error}"))?,
    ));
    match facts.attempt {
        Some(manifest) => {
            // The attempt manifest is bound to the repository head it was
            // recorded at; an attempt recorded against another head is stale
            // evidence for this snapshot, not current status.
            let mut source = RepairCardDetailSource::current(
                RepairCardDetailFamily::RepairAttemptStatus,
                "ripr agent status --json",
                serde_json::to_value(manifest)
                    .map_err(|error| format!("agent card attempt content failed: {error}"))?,
            );
            if manifest.repository_head != facts.repository_head {
                source.state = RepairCardDetailState::Stale;
            }
            sources.push(source);
        }
        None => sources.push(RepairCardDetailSource::unavailable(
            RepairCardDetailFamily::RepairAttemptStatus,
            "no repair attempt is recorded for this seam",
        )),
    }
    sources.push(RepairCardDetailSource::unavailable(
        RepairCardDetailFamily::FocusedProofReceipt,
        "focused-proof receipts are written by the repair journey; none is recorded for this seam",
    ));
    sources.push(RepairCardDetailSource::unavailable(
        RepairCardDetailFamily::MutationCalibration,
        "mutation calibration is optional and never required to close a card; none is produced for this seam",
    ));
    Ok(sources)
}

/// What the seam-finding join yields for one seam: the projected witness (with
/// its finding id) and the bound finding's own canonical gap id. Binding is
/// not projection, so the gap id can be present without a witness.
#[derive(Default)]
struct SeamWitnessBinding {
    witness: Option<(String, DiagnosticWitness)>,
    finding_gap_id: Option<String>,
    unreferenced_new_function: bool,
}

/// Run the check pipeline and project the witness for the finding that names
/// this seam's canonical gap, when one exists. The witness is the single
/// instruction authority (`FixInstructionSummary::from_witness`); no second
/// derivation happens here.
fn witness_for_seam(
    root: &Path,
    config: &RiprConfig,
    entry: &ClassifiedSeam,
    canonical_gap_id: Option<&str>,
    candidate_seams: &[ClassifiedSeam],
    worktree: bool,
    base: Option<&str>,
) -> Result<SeamWitnessBinding, String> {
    // The expensive workspace check only feeds the canonical-gap match; with
    // no gap id the match cannot bind, so skip the analysis entirely.
    if canonical_gap_id.is_none() {
        return Ok(SeamWitnessBinding::default());
    }
    let input = CheckInput {
        root: root.to_path_buf(),
        base: base.map(str::to_string),
        git_timeout: Some(super::default_cli_git_timeout()),
        ..Default::default()
    };
    // #11397: the seam inventory this card was bound from reads the working
    // tree. When the card's evidence has uncommitted edits, the witness pass
    // must read them too; a committed-history pass finds "0 findings" for a
    // gap `ripr check` reports and the card then says it has no witness.
    let checked = if worktree {
        check_workspace_worktree_with_config_typed(input, config)
    } else {
        check_workspace_with_config_typed(input, config)
    };
    let output = match checked {
        Ok((output, _, _)) => output,
        // #17670: the witness only enriches the card for a seam the caller
        // already named; it is not the repair decision. When the comparison
        // base does not resolve (no default base in the repository, such as
        // a `trunk` branch without `origin/HEAD`, or a `ripr repair --base`
        // whose ref the selection already warned about), bind no witness.
        // An explicit base is never swapped for the default one, so the card
        // never shows evidence from a comparison the caller did not ask for.
        // Every other analysis failure still fails closed.
        Err(error)
            if error.check_failure_kind()
                == Some(crate::core_error::CheckFailureKind::BaseUnresolvable) =>
        {
            return Ok(SeamWitnessBinding::default());
        }
        Err(error) => {
            return Err(format!(
                "agent card could not run the witness analysis: {error}"
            ));
        }
    };
    Ok(SeamWitnessBinding {
        witness: witness_from_findings(&output.findings, entry, canonical_gap_id, candidate_seams),
        finding_gap_id: bound_finding_gap_id(
            &output.findings,
            entry,
            canonical_gap_id,
            candidate_seams,
        ),
        unreferenced_new_function: bound_finding_is_unreferenced_new_function(
            &output.findings,
            entry,
            canonical_gap_id,
            candidate_seams,
        ),
    })
}

/// Select the finding that names this seam's canonical gap from an
/// already-completed finding set, without projecting a witness. The
/// owner-match rule is the single seam↔finding binding authority: consumers
/// that already hold a completed analysis (the LSP snapshot, the MCP
/// snapshot) bind the finding here instead of re-running the check pipeline,
/// and no consumer may re-derive the match.
///
/// Two branches, in order. The content-hash branch binds a finding whose gap
/// id is this seam's own canonical gap id with this seam's owner (exact
/// identity; first match wins and ends the search). The producer branch
/// binds a finding whose producer-structured gap (file, owner, probe family)
/// names this seam — the identity producers actually emit on findings, which
/// never carry the content-hash id (#7162) — and only when this seam is the
/// uniquely most-specific claimant among `candidate_seams` (#7179): sibling
/// findings that share the shape stay ambiguous and bind nothing, enclosing
/// outer seams yield to more-specific inner spans, and competing minimal
/// claimants (same-point twins, identical spans, spanless twins, or crossing
/// spans) stay ambiguous rather than crediting the wrong seam.
///
/// Binding is not projection: a bound finding does not always project a
/// witness (a fully exposed finding is deliberately never relabeled as a
/// gap), while the binding itself still holds — the MCP card binds its seam
/// to its item exactly where the CLI binds its optional witness.
pub(crate) fn finding_for_seam<'a>(
    findings: &'a [crate::domain::Finding],
    entry: &ClassifiedSeam,
    canonical_gap_id: Option<&str>,
    candidate_seams: &[ClassifiedSeam],
) -> Option<&'a crate::domain::Finding> {
    // The content-hash id is the headline-eligibility ticket, not the finding
    // locator: only seams that carry one bind a finding, so the expensive
    // analysis skip in `witness_for_seam` and the non-headline no-witness
    // posture both hold on every branch.
    let gap_id = canonical_gap_id?;
    if let Some(hit) = findings.iter().find(|finding| {
        finding
            .canonical_gap
            .as_ref()
            .is_some_and(|gap| gap_names_seam(gap, gap_id, entry.seam.owner()))
    }) {
        return Some(hit);
    }
    let mut matches = findings.iter().filter(|finding| {
        finding
            .canonical_gap
            .as_ref()
            .is_some_and(|gap| producer_candidate_qualifies(entry, finding, gap, candidate_seams))
    });
    let hit = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    Some(hit)
}

/// Whether `finding` names `entry` by its producer gap's file, owner, probe
/// family and line, with no canonical gap id involved (#10702). A strongly
/// gripped seam carries no canonical gap id (only headline-eligible classes
/// do), so [`finding_for_seam`] can never bind a finding to it; this is the
/// same producer-structured join and most-specific-claimant rule, asked
/// without the content-hash ticket. It binds nothing for repair: the caller
/// uses it only to name why a gap or limit finding sits on an already gripped
/// seam.
pub(crate) fn finding_names_seam_by_location(
    finding: &crate::domain::Finding,
    entry: &ClassifiedSeam,
    candidate_seams: &[ClassifiedSeam],
) -> bool {
    finding
        .canonical_gap
        .as_ref()
        .is_some_and(|gap| producer_candidate_qualifies(entry, finding, gap, candidate_seams))
}

/// The seams in `candidate_seams` that each name `finding`'s changed line as
/// its most specific claimant, so the finding binds none of them (#15157): a
/// changed `a < b && c == d` line holds one predicate seam per comparison, and
/// the join above refuses to pick between same-line, same-kind twins. The
/// check screen uses the list only to say that the changed line holds several
/// spots instead of claiming that no spot could be tied to it; it binds
/// nothing for repair. Fewer than two means no such tie.
pub(crate) fn seams_tied_on_finding_line<'a>(
    finding: &crate::domain::Finding,
    candidate_seams: &'a [ClassifiedSeam],
) -> Vec<&'a ClassifiedSeam> {
    let Some(gap) = finding.canonical_gap.as_ref() else {
        return Vec::new();
    };
    let line = finding.probe.location.line;
    let naming: Vec<&ClassifiedSeam> = candidate_seams
        .iter()
        .filter(|entry| producer_gap_names_seam(gap, &entry.seam, line))
        .collect();
    let tied: Vec<&ClassifiedSeam> = naming
        .iter()
        .copied()
        .filter(|entry| {
            !naming.iter().any(|other| {
                other.seam.id() != entry.seam.id() && entry.seam.strictly_encloses(&other.seam)
            })
        })
        .collect();
    if tied.len() < 2 { Vec::new() } else { tied }
}

/// The canonical gap id of the finding the shared [`finding_for_seam`] join
/// binds to this seam, as `ripr check` / `ripr_list_gaps` print it. Binding is
/// not projection: this is present for a bound finding that projects no
/// witness too.
pub(crate) fn bound_finding_gap_id(
    findings: &[crate::domain::Finding],
    entry: &ClassifiedSeam,
    canonical_gap_id: Option<&str>,
    candidate_seams: &[ClassifiedSeam],
) -> Option<String> {
    finding_for_seam(findings, entry, canonical_gap_id, candidate_seams)
        .and_then(|finding| finding.canonical_gap.as_ref().map(|gap| gap.id.clone()))
}

/// Whether the finding bound to this seam (the shared [`finding_for_seam`]
/// join) is a new function no workspace code calls (#14919, #15926).
pub(crate) fn bound_finding_is_unreferenced_new_function(
    findings: &[crate::domain::Finding],
    entry: &ClassifiedSeam,
    canonical_gap_id: Option<&str>,
    candidate_seams: &[ClassifiedSeam],
) -> bool {
    finding_for_seam(findings, entry, canonical_gap_id, candidate_seams)
        .is_some_and(crate::domain::Finding::is_unreferenced_no_static_path)
}

/// A bound candidate-current no-path finding can veto a suggested start
/// when the seam inventory also finds no test path (#4668). An instant
/// changed-line finding may miss existing tests that the seam inventory
/// traces, so it cannot veto a reached seam. Use the full occurrence join
/// before applying the same unreferenced-owner exception as `ripr check`.
/// A `static_unknown` finding that abstains only because a narrow run did
/// not search unindexed test files (#5316) vetoes the same way.
pub(crate) fn bound_no_path_start_refusal<'a>(
    findings: &'a [crate::domain::Finding],
    entry: &ClassifiedSeam,
    candidate_seams: &[ClassifiedSeam],
) -> Option<&'a crate::domain::Finding> {
    if entry.evidence.reach.state != crate::domain::StageState::No {
        return None;
    }
    let eligibility = repair_packet_eligibility(entry);
    let Some(finding) = finding_for_seam(
        findings,
        entry,
        eligibility.readiness.canonical_gap_id.as_deref(),
        candidate_seams,
    ) else {
        // #5316: the abstained finding is not headline-eligible, so it mints
        // no canonical gap and the join above binds nothing. Any such
        // finding whose changed line falls on this seam in the seam's file
        // still vetoes, without the owner and kind match a binding needs:
        // over-matching only withholds a start.
        return findings.iter().find(|finding| {
            partial_index_abstention(finding)
                && finding.is_candidate_actionable()
                && finding.probe.location.file.ends_with(entry.seam.file())
                && probe_line_names_seam(finding.probe.location.line, &entry.seam)
        });
    };
    ((finding.class == crate::domain::ExposureClass::NoStaticPath
        || partial_index_abstention(finding))
        && finding.is_candidate_actionable()
        && super::gap_bound_repair::finding_is_static_limited(finding)
        && !workspace_reads_uncalled_value(finding, entry)
        && finding_names_seam_by_location(finding, entry, candidate_seams))
    .then_some(finding)
}

/// Whether the seam inventory, which reads the whole workspace, found that
/// nothing calls the changed function whose return value this is (#20755),
/// while `check` indexed too few files to say so: its default run leaves out a
/// workspace member that does not depend on the changed one, and an instant
/// run reads less still. The narrower
/// reading is no reason to refuse the start `ripr pilot` prints for the same
/// seam. A finding that names its own static limit keeps its veto.
pub(crate) fn workspace_reads_uncalled_value(
    finding: &crate::domain::Finding,
    entry: &ClassifiedSeam,
) -> bool {
    finding.static_limit_kind.is_none() && entry.evidence.owner_is_uncalled_value()
}

/// A `static_unknown` finding that abstains from a definite no-path only
/// because a narrow run did not search unindexed test files (#5316).
fn partial_index_abstention(finding: &crate::domain::Finding) -> bool {
    finding.class == crate::domain::ExposureClass::StaticUnknown
        && finding
            .evidence
            .iter()
            .any(|line| line.starts_with("partial_index_reach: "))
}

/// Project the witness for the finding that names this seam's canonical gap
/// from an already-completed finding set: the shared [`finding_for_seam`]
/// join, then the witness projection. Projection can still refuse a bound
/// finding (a fully exposed finding projects no witness); the card then
/// carries no witness — never another finding's.
pub(crate) fn witness_from_findings(
    findings: &[crate::domain::Finding],
    entry: &ClassifiedSeam,
    canonical_gap_id: Option<&str>,
    candidate_seams: &[ClassifiedSeam],
) -> Option<(String, DiagnosticWitness)> {
    let hit = finding_for_seam(findings, entry, canonical_gap_id, candidate_seams)?;
    DiagnosticWitness::from_finding(hit).map(|witness| (hit.id.clone(), witness))
}

/// A canonical gap id is content-derived and excludes the source location, so
/// sibling seams can share one id; the id match alone would credit this seam
/// with another seam's witness. The owner is the discriminating identity and
/// must match this seam's owner.
fn gap_names_seam(gap: &FindingCanonicalGap, gap_id: &str, owner: &str) -> bool {
    gap.id == gap_id && gap.owner == owner
}

/// Whether a finding's producer gap names this seam and this seam is the
/// uniquely most-specific claimant among all candidate seams.
///
/// A finding matches a seam when its file, owner, and probe family match
/// and its probe line falls on the seam (#7177). When multiple candidate
/// seams claim the same finding (same file/owner/kind containing the probe
/// line), most-specific span selection applies (#7179):
/// - If `entry` strictly encloses any sibling claimant, `entry` is an outer
///   seam and yields to the more-specific inner seam.
/// - If any sibling claimant does not strictly enclose `entry`, that sibling
///   is a competing minimal claimant (identical span, same-line spanless twin,
///   or crossing span): the collision is ambiguous and refuses (fail-closed).
/// - Otherwise, every other claimant strictly encloses `entry`, making
///   `entry` the unique most-specific seam.
fn producer_candidate_qualifies(
    entry: &ClassifiedSeam,
    finding: &crate::domain::Finding,
    gap: &FindingCanonicalGap,
    candidate_seams: &[ClassifiedSeam],
) -> bool {
    if !producer_gap_names_seam(gap, &entry.seam, finding.probe.location.line) {
        return false;
    }
    for sibling in candidate_seams {
        if sibling.seam.id() == entry.seam.id() {
            continue;
        }
        if producer_gap_names_seam(gap, &sibling.seam, finding.probe.location.line) {
            if entry.seam.strictly_encloses(&sibling.seam) {
                return false;
            }
            if !sibling.seam.strictly_encloses(&entry.seam) {
                return false;
            }
        }
    }
    true
}

/// The producer-structured half of the seam↔finding join: a finding's
/// producer gap names this seam when its stable file, owner, and probe
/// family all name the seam's own and its probe line falls on the seam.
/// Producers mint `gap:<lang>:…` finding
/// identities from the same index facts seams carry (file, symbol owner,
/// probe shape) but never the seam's content-hash id, so the content-hash
/// branch alone can never bind a produced finding — this branch is the join
/// that can (#7162). The owner comparison accepts the live rust-index symbol
/// id spelling (`{file}::{qualified}`, which the Rust producer's
/// `qualified_owner` strips to the gap owner at mint time) as well as the
/// bare owner hand-built seams carry; a gap id shared with a sibling owner
/// still never credits this seam. The line check splits twin seams of one
/// function that share file, owner, and kind: without it one finding binds
/// every twin, crediting unchanged seams with the changed seam's witness
/// (#7177).
fn producer_gap_names_seam(gap: &FindingCanonicalGap, seam: &RepoSeam, probe_line: usize) -> bool {
    let seam_file = crate::analysis::stable_path_text(seam.file());
    if gap.file != seam_file {
        return false;
    }
    if !gap_owner_names_seam_owner(gap, seam, &seam_file) {
        return false;
    }
    if crate::analysis::seam_kind_for_probe_family(&gap.probe_kind) != Some(seam.kind()) {
        return false;
    }
    probe_line_names_seam(probe_line, seam)
}

/// The owner half of every seam-to-finding join above: the gap's owner is
/// the seam's owner, bare or under the seam's stable file path. Both joins
/// ([`gap_names_seam`]'s exact owner and [`producer_gap_names_seam`]) need it,
/// so a seam this refuses can never bind a finding with this gap.
fn gap_owner_names_seam_owner(gap: &FindingCanonicalGap, seam: &RepoSeam, seam_file: &str) -> bool {
    let owner = seam.owner();
    gap.owner == owner
        || owner
            .strip_prefix(seam_file)
            .and_then(|tail| tail.strip_prefix("::"))
            == Some(gap.owner.as_str())
}

/// Whether `seam` could be bound to a finding whose canonical gap is `gap`
/// by [`finding_for_seam`] or named by the location joins
/// ([`finding_names_seam_by_location`], [`seams_tied_on_finding_line`]):
/// every one of them requires the gap's owner on the seam. The file is left
/// unchecked (the exact-id join does not read it), so this never refuses a
/// seam a join could accept. A caller may classify just the seams some
/// finding's gap names this way (#18343).
pub(crate) fn seam_may_name_gap(gap: &FindingCanonicalGap, seam: &RepoSeam) -> bool {
    let seam_file = crate::analysis::stable_path_text(seam.file());
    gap_owner_names_seam_owner(gap, seam, &seam_file)
}

/// The seams of the selected finding's file whose classification
/// `repair_route_lookup` (`ripr check`'s repair-start line) can read, as one flag per seam (#18343).
///
/// The route reads a seam's entry only when `gap` (the selected finding's
/// canonical gap) names it: every join that binds a seam to that finding or
/// names one for it requires that (`seam_may_name_gap`). Binding such a seam
/// also asks every other finding whether it claims the seam, and a finding
/// claims it only when its own gap names it; that finding's claim then
/// compares the seam with each sibling its gap names. So the kept seams are
/// those `gap` names plus those named by any finding's gap that also names
/// one of them. Every other seam's entry is never read.
pub(crate) fn seams_a_finding_join_reads(
    gap: &FindingCanonicalGap,
    findings: &[crate::domain::Finding],
    seams: &[RepoSeam],
) -> Vec<bool> {
    let named: Vec<bool> = seams
        .iter()
        .map(|seam| seam_may_name_gap(gap, seam))
        .collect();
    let competing: Vec<&FindingCanonicalGap> = findings
        .iter()
        .filter_map(|finding| finding.canonical_gap.as_ref())
        .filter(|other| {
            seams
                .iter()
                .zip(&named)
                .any(|(seam, named)| *named && seam_may_name_gap(other, seam))
        })
        .collect();
    seams
        .iter()
        .zip(named)
        .map(|(seam, named)| named || competing.iter().any(|other| seam_may_name_gap(other, seam)))
        .collect()
}

/// Whether a 1-based probe line falls on the seam: inside its parser span
/// when one is recorded, else exactly its display line. Line 0 (unplaced)
/// never names a seam. Same-line same-kind twins without spans and nested
/// same-kind spans are resolved across candidate seams by
/// [`producer_candidate_qualifies`] (#7177, #7179).
fn probe_line_names_seam(probe_line: usize, seam: &RepoSeam) -> bool {
    if probe_line == 0 {
        return false;
    }
    match seam.span() {
        Some(span) => (span.start_line..=span.end_line).contains(&probe_line),
        None => seam.display_line() == probe_line,
    }
}

/// The portable workspace identity is producer-owned through the admitted
/// test-target evidence (the `TestTargetEvidence` precedent). When nothing on
/// this seam names it, the card refuses to mint one: identity is never
/// fabricated from a checkout path. Exposed crate-internally so the LSP
/// editor projection (#4668) consumes the exact same derivation.
pub(crate) fn workspace_identity_for(
    entry: &ClassifiedSeam,
    readiness: &RepairRouteReadiness,
) -> Result<String, String> {
    workspace_identity_naming_route(
        entry,
        readiness,
        &format!(
            "ripr agent packet --seam-id {} --json",
            shell_arg(entry.seam.id().as_str())
        ),
    )
}

/// The `ripr agent packet` command a CLI user can paste from any working
/// directory: the root binds against the invocation's working directory
/// (#3999), the way `first-pr` and the `agent card` refusal remedies bind it.
/// Presentation only; the card's typed next action and its detail routes
/// keep their portable spelling and never enter identity with a checkout path.
pub(crate) fn bound_packet_command(root: &Path, seam_id: &str) -> String {
    agent_inspection_command_spec(
        AgentArtifactRoute::Packet,
        &bound_root(&root.to_string_lossy()),
        seam_id,
    )
    .display
}

/// [`workspace_identity_for`] with the caller's packet route in the refusal:
/// the editor and MCP projections name the portable route, the CLI names the
/// bound one.
fn workspace_identity_naming_route(
    entry: &ClassifiedSeam,
    readiness: &RepairRouteReadiness,
    packet_route: &str,
) -> Result<String, String> {
    if let RepairTargetSelection::Existing(target) = &readiness.target_selection {
        return Ok(target.workspace_identity().to_string());
    }
    // #13203 A0: a producer-owned proposal names the portable identity the
    // producer minted from the workspace authority. The selection must be the
    // very proposal the seam's admitted evidence carries; a proposal the
    // evidence does not hold, or one whose producer could not name the
    // workspace, mints nothing and falls through to the refusal below.
    if let RepairTargetSelection::Proposed(proposal) = &readiness.target_selection
        && !proposal.workspace_identity.is_empty()
        && entry
            .evidence
            .new_test_target
            .as_ref()
            .and_then(|admission| admission.proposal.as_ref())
            == Some(proposal)
    {
        return Ok(proposal.workspace_identity.clone());
    }
    for test in &entry.evidence.related_tests {
        if let Some(target) = &test.test_target {
            return Ok(target.workspace_identity().to_string());
        }
    }
    Err(format!(
        "agent card cannot name the portable workspace identity for gap `{}`: no admitted test-target evidence names it; run `{packet_route}` for the full evidence packet",
        entry.seam.id().as_str()
    ))
}

/// The most recently created recorded attempt for this seam, if any. Attempt
/// ids are content hashes (not time-ordered), so recency is the manifest's
/// own `created_unix_ms`. Exposed crate-internally so the LSP editor
/// projection (#4668) binds attempt state through the same inventory.
pub(crate) fn latest_attempt_for_seam(
    root: &Path,
    seam_id: &str,
) -> Result<Option<RepairAttemptManifest>, String> {
    let attempts = inventory_repair_attempts(root)?;
    Ok(attempts
        .into_iter()
        .filter_map(|entry| match entry {
            RepairAttemptInventoryEntry::Valid(manifest) if manifest.seam_id == seam_id => {
                Some(*manifest)
            }
            _ => None,
        })
        .max_by_key(|manifest| manifest.created_unix_ms))
}

#[cfg(test)]
pub(crate) mod tests;
