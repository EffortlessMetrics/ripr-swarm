//! MCP RepairCard projection (#4668, RIPR-SPEC-0215).
//!
//! `ripr_get_repair_card` / `ripr://repair-card/{canonical_id}` project
//! the same versioned [`crate::domain::RepairCardV1`] the CLI
//! `ripr agent card` handoff (#4667) and the standard-LSP projection
//! (RIPR-SPEC-0198) consume, for one canonical item of the committed
//! snapshot. The adapter owns framing only: every card fact is bound through
//! the shared `crate::app::repair_card_handoff` authorities, and the card
//! itself is assembled by the same pure [`assemble_repair_card`] projection —
//! the MCP layer never re-derives readiness, identity, currentness, or route
//! state and never reconstructs a card from weaker evidence.
//!
//! Two transport facts are snapshot-bound instead of request-bound, because
//! ADR 0022 forbids the adapter from launching git per read: the repository
//! head and the evidence-scope dirty-state probe are captured once when
//! `ripr_refresh` commits the snapshot (the one bounded analysis attempt),
//! alongside the shared diff-scoped seam inventory the card producer
//! consumes. A card therefore binds the *analyzed* head of its snapshot, and
//! post-refresh edits stay invisible until the next refresh — the session's
//! existing freshness contract. The durable repair-attempt store, by
//! contrast, is plain filesystem state and is re-read live at card-read time
//! through the same inventory the CLI and LSP card producers run.

use super::gaps::GapItem;
use super::workspace::{
    AttemptFailure, CODE_ANALYSIS_FAILED, CODE_NO_SNAPSHOT, CODE_STALE_SNAPSHOT,
    CODE_WORKSPACE_UNAVAILABLE, RECOVERY_REPAIR_TOO_LARGE, Snapshot, WorkspaceSession,
    bounded_document,
};
use crate::agent::artifact::git_output;
use crate::agent::command_specs::{AgentArtifactRoute, agent_inspection_command_spec};
use crate::analysis::ClassifiedSeam;
use crate::analysis::repair_route::repair_packet_eligibility;
use crate::app::agent_brief::AgentBriefPolicy;
use crate::app::repair_card_handoff::{
    AgentCardError, SeamCardFacts, assemble_repair_card, bound_finding_gap_id, card_packet_json,
    finding_for_seam, latest_attempt_for_seam, witness_from_findings, workspace_identity_for,
};
use crate::app::task_first::{
    RepairSubjectOutcome, resolve_repair_subject_in, unknown_repair_item_reason,
};
use crate::config::RiprConfig;
use crate::domain::{AgentCardRefusalKind, Finding, RepairCardSnapshotCurrentness};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub(crate) const REPAIR_CARD_SCHEMA_VERSION: &str = "ripr-mcp-repair-card-v1";

/// `ripr_get_repair_card` — the tool name travels in one const so the
/// descriptor, the dispatch, and the help text cannot drift apart.
pub(crate) const GET_REPAIR_CARD_TOOL_NAME: &str = "ripr_get_repair_card";

/// `ripr://repair-card/{canonical_id}` — the resource template routes
/// canonical item ids exactly like `ripr://gap/{canonical_id}`.
pub(crate) const REPAIR_CARD_TEMPLATE: &str = "ripr://repair-card/{canonical_id}";

/// Typed failure codes this slice adds to the shared wire vocabulary. The
/// spellings are the [`AgentCardRefusalKind`] wire spellings the CLI
/// `agent_card_refusal` envelope already pins, so one machine state names
/// one refusal on every transport. `policy_omitted` is reached through the
/// refresh-time configuration (#10718); `witness_unavailable` stays named for
/// wire stability even though this slice cannot reach it (the witness binds
/// from committed findings without a failing producer call).
pub(crate) const CODE_SEAM_NOT_FOUND: &str = "seam_not_found";
pub(crate) const CODE_POLICY_OMITTED: &str = "policy_omitted";
pub(crate) const CODE_WITNESS_UNAVAILABLE: &str = "witness_unavailable";
pub(crate) const CODE_IDENTITY_UNNAMEABLE: &str = "identity_unnameable";
pub(crate) const CODE_BUDGET_OVERFLOW: &str = "budget_overflow";
/// Raised when the repo-wide seam inventory is truncated by the seam limit or
/// its completeness cannot be established (#9231), mirroring `ripr agent
/// card`'s own incomplete-inventory refusal.
pub(crate) const CODE_INCOMPLETE_INVENTORY: &str = "incomplete_inventory";

/// The repair-card producer facts bound when one bounded analysis attempt
/// commits the snapshot. `ripr_refresh` is the only analysis the adapter ever
/// runs (ADR 0022); capturing the card producers there keeps every card read
/// a pure projection over committed state plus the live durable attempt
/// store.
#[derive(Clone, Debug)]
pub(crate) struct SnapshotCardProducers {
    /// The analyzed repository head (`git rev-parse HEAD` at commit time).
    /// The card's semantic identity binds this head; the adapter never
    /// re-resolves git state per read.
    pub(crate) repository_head: String,
    /// The seams that owner-discriminated bind a snapshot canonical item,
    /// each with its commit-time evidence-scope currentness probe.
    pub(crate) bindings: Vec<SeamCardBinding>,
    /// The candidate seams discovered during commit, used for most-specific
    /// span selection (#7179).
    pub(crate) candidate_seams: Vec<ClassifiedSeam>,
    /// Whether the repo-wide seam inventory `ripr agent card` consults was
    /// complete when this snapshot committed (#9231). A card read refuses
    /// with `incomplete_inventory` unless it is `Complete`, exactly like the
    /// CLI, so a truncated or unverified inventory never reports a ready card.
    pub(crate) completeness: super::repair_admission::InventoryCompleteness,
    /// The resolved workspace configuration the refresh ran under. The card
    /// read applies the same agent-policy omission gate `ripr agent card`
    /// applies before it assembles a card (#10718), so a class the policy
    /// omits refuses here with the CLI's own typed `policy_omitted` instead
    /// of projecting a card the CLI would refuse.
    pub(crate) config: RiprConfig,
    /// The raw Rust bytes the refresh's inventory captured (#7357). The card
    /// request re-verifies the digests of only the files its evidence is bound
    /// to, so an edit after the refresh refuses instead of serving a card over
    /// bytes the snapshot never described.
    pub(crate) consumed_sources: crate::analysis::consumed_source::ConsumedRustSources,
}

/// One seam bound to one snapshot canonical item at commit time.
#[derive(Clone, Debug)]
pub(crate) struct SeamCardBinding {
    /// The snapshot canonical item id this seam's readiness gap names.
    pub(crate) item_canonical_id: String,
    pub(crate) seam: ClassifiedSeam,
    /// The bounded dirty-state probe over the files this card's evidence
    /// binds, observed while the committing attempt ran.
    pub(crate) currentness: RepairCardSnapshotCurrentness,
}

/// Extract the canonical item id from a `ripr://repair-card/{id}` resource
/// URI. The canonical id embeds a workspace-relative path (Python, and
/// since #5268 Rust), so the suffix is read whole: the `ripr://repair-card/`
/// prefix alone routes the URI, and only an empty suffix fails. One
/// trailing slash is normalized away (#9895, `trim_one_trailing_slash`).
pub(crate) fn repair_card_resource_id(uri: &str) -> Option<&str> {
    uri.strip_prefix("ripr://repair-card/")
        .map(super::gaps::trim_one_trailing_slash)
        // A residual trailing slash means the URI carried more than one —
        // that id does not exist. Canonical ids embed workspace-relative
        // paths, so only the trailing position is rejected.
        .filter(|id| !id.is_empty() && !id.ends_with('/'))
}

/// Changed-file scope for the card inventory, in the inventory's own
/// spelling. The discovery corpus is bare workspace-relative (`discover`
/// strips the root before pushing), while item files render through the
/// shared finding-location owner with its `./` prefix (#5996) and
/// stable-path `%` escaping, so the prefix is normalized away, the escaping
/// is decoded, and the changed-file intersection matches. Joining the root
/// would absolutize them and lose every changed seam; an out-of-root item
/// keeps its absolute fallback spelling and simply matches nothing.
fn inventory_changed_files(root: &Path, findings: &[Finding]) -> Vec<PathBuf> {
    findings
        .iter()
        .map(|finding| {
            let file = crate::analysis::finding_location_text(root, &finding.probe.location.file);
            crate::analysis::decode_stable_path_text(
                file.strip_prefix("./").unwrap_or(file.as_str()),
            )
        })
        .collect()
}

/// The seam inventory one refresh gathers once for every seam-level
/// consumer: the analyzed head and the diff-scoped classified seams over the
/// committed findings' files and owners.
#[derive(Clone, Debug)]
pub(crate) struct SeamInventory {
    pub(crate) repository_head: String,
    pub(crate) candidate_seams: Vec<ClassifiedSeam>,
    /// Whether the repo-wide inventory `ripr repair` consults is complete
    /// (#9108); the diff-scoped `candidate_seams` carry no seam-limit fact.
    pub(crate) completeness: super::repair_admission::InventoryCompleteness,
    /// The configuration the inventory ran under, carried to the card read.
    pub(crate) config: RiprConfig,
    /// The raw Rust bytes this inventory run observed over its corpus (#7357),
    /// as the producer recorded them. Empty when no inventory ran or the
    /// no-impact fast path read no Rust content; consumers treat empty as
    /// unobserved, never as agreement.
    pub(crate) consumed_sources: crate::analysis::consumed_source::ConsumedRustSources,
}

/// Gather the refresh's seam inventory. This runs inside the refresh attempt
/// (the adapter's single allowed analysis), after the shared check authority
/// completed: the diff-scoped seam inventory over the findings' own files
/// supplies the same classified seams the CLI card producer and the shared
/// repair validator consume, and the analyzed head is resolved once. The
/// inventory runs under the same resolved workspace configuration as the
/// snapshot's findings (#6825 review): a configured oracle strength or
/// harness registration must not classify seams differently from the
/// committed items. Any failure fails the attempt: the snapshot commits
/// complete or not at all.
pub(crate) fn gather_seam_inventory(
    root: &Path,
    config: &RiprConfig,
    findings: &[Finding],
) -> Result<SeamInventory, AttemptFailure> {
    let repository_head = git_output(root, &["rev-parse", "HEAD"])
        .map_err(|error| {
            AttemptFailure::new(
                CODE_ANALYSIS_FAILED,
                format!("the analyzed repository head could not be resolved: {error}"),
                "retry with ripr_refresh",
            )
        })?
        .trim()
        .to_string();
    let mut candidate_seams = Vec::new();
    let mut consumed_sources = crate::analysis::consumed_source::ConsumedRustSources::default();
    let mut completeness = super::repair_admission::InventoryCompleteness::Complete;
    if !findings.is_empty() {
        // The CLI resolves a repair item against the repo-wide inventory and
        // errors when the seam limit truncated it. The diff-scoped inventory
        // carries no such fact on its own, so it also derives the limit fact
        // from the index it already built (a count-only seam walk, no
        // repo-wide evidence or classification), keeping a small-diff refresh
        // off a full-repo classification (#9108).
        let changed_files = inventory_changed_files(root, findings);
        let changed_owner_names = findings
            .iter()
            .filter_map(|finding| finding.canonical_gap.as_ref().map(|gap| gap.owner.clone()))
            .collect::<Vec<_>>();
        let scoped = crate::analysis::inventory_diff_scoped_bound_seams_at_with_config(
            root,
            config,
            &changed_files,
            &changed_owner_names,
        )
        .map_err(|error| {
            AttemptFailure::new(
                CODE_ANALYSIS_FAILED,
                format!("the seam inventory authority failed during refresh: {error}"),
                "retry with ripr_refresh; if the failure persists, run `ripr agent packet` in the repository",
            )
        })?;
        completeness = match scoped.repo_seam_limit {
            Some(limit) => {
                // A default-cap cut within the repair ceiling is judged the way
                // `ripr repair` judges it: rerun once at the exact total (#1887).
                let widen = matches!(
                    &limit,
                    Ok(Some(info)) if crate::app::task_first::repair_widened_cap(info).is_some()
                );
                if widen {
                    super::repair_admission::InventoryCompleteness::from_inventory_limit(
                        crate::app::task_first::inventory_for_repair(root, config)
                            .map(|(_, limit_info)| limit_info),
                    )
                } else {
                    super::repair_admission::InventoryCompleteness::from_inventory_limit(limit)
                }
            }
            // No index was built (the no-impact fast path), so the limit fact
            // is unknown: fall back to the repo-wide authority, fail closed.
            None => super::repair_admission::InventoryCompleteness::from_inventory_limit(
                crate::app::task_first::inventory_for_repair(root, config)
                    .map(|(_, limit_info)| limit_info),
            ),
        }
        .with_evidence_limitations(&scoped.evidence_limitations);
        consumed_sources = scoped.consumed_sources;
        candidate_seams = scoped.classified;
    }
    Ok(SeamInventory {
        repository_head,
        candidate_seams,
        completeness,
        config: config.clone(),
        consumed_sources,
    })
}

/// Re-verify, at request time, the captured consumed-source digests of only
/// the files one card's evidence is bound to. The refresh-time probe and
/// custody are not re-run per read, and the server does not watch the
/// worktree, so a source edit after the refresh would otherwise ride a card
/// (or a prepared repair transaction) labeled current. The shared custody
/// owner decides; this adapter reads bytes only. Both `ripr_get_repair_card`
/// and `ripr_prepare_repair` call this one check and refuse with the same
/// typed `stale_snapshot` failure (#15240).
pub(super) fn verify_consumed_source_custody(
    root: &Path,
    snapshot: &Snapshot,
    item: &GapItem,
    producers: &SnapshotCardProducers,
    entry: &ClassifiedSeam,
    surface: &str,
) -> Result<(), AttemptFailure> {
    let evidence_paths = crate::app::repair_card_handoff::evidence_probe_paths(entry);
    verify_consumed_paths(root, snapshot, item, producers, &evidence_paths, surface)
}

/// The native repo-relative path a rendered item or fix-site spelling names,
/// in the spelling the captured digests are keyed by (the inventory records
/// the native relative path it read). Rendered text is stable path text with
/// a `./` prefix on item locations, so the leading `./` (repeated `./` and
/// `.//` included) is dropped and the `%XX` layer is decoded: on Unix a
/// literal backslash is a file-name byte the renderer spells `%5C`, and it
/// decodes back to that byte rather than to a separator (#15908). Only on
/// Windows is a backslash a separator, so only there is it unified to `/`
/// before the prefix is stripped. Absolute and `..` paths are left as written
/// so they stay uncapturable.
pub(super) fn native_item_path(rendered: &str) -> PathBuf {
    let unified = if cfg!(windows) {
        rendered.replace('\\', "/")
    } else {
        rendered.to_string()
    };
    let mut rest = unified.as_str();
    while let Some(stripped) = rest.strip_prefix("./") {
        rest = stripped.trim_start_matches('/');
    }
    crate::analysis::decode_stable_path_text(rest)
}

/// The same digest comparison over an explicit set of native repo-relative
/// paths (#15240): the caller names the files in their native spelling (seam
/// evidence paths as recorded, rendered item paths through
/// [`native_item_path`]); nothing here rewrites a path, the shared custody
/// owner decides, and the typed `stale_snapshot` refusal is identical.
pub(super) fn verify_consumed_paths(
    root: &Path,
    snapshot: &Snapshot,
    item: &GapItem,
    producers: &SnapshotCardProducers,
    paths: &[PathBuf],
    surface: &str,
) -> Result<(), AttemptFailure> {
    if let Some(drift) = producers
        .consumed_sources
        .first_drift(paths.iter().map(PathBuf::as_path), |relative| {
            std::fs::read(root.join(relative)).ok()
        })
    {
        return Err(AttemptFailure::new(
            CODE_STALE_SNAPSHOT,
            format!(
                "{surface} for canonical item {} is unavailable: {}; the snapshot no longer describes the files on disk",
                item.canonical_id,
                drift.describe()
            ),
            "run ripr_refresh again to analyze the current source, then retry",
        )
        .with_data(json!({ "current_snapshot_id": snapshot.snapshot_id })));
    }
    Ok(())
}

/// Bind the repair-card producers into one committing snapshot from the
/// refresh's seam inventory: each owner-discriminated binding records its
/// evidence-scope currentness probe. Any failure fails the attempt: the
/// snapshot commits complete or not at all, so the card surface can never
/// silently vanish under a served snapshot identity.
pub(crate) fn bind_snapshot_card_producers(
    root: &Path,
    inventory: SeamInventory,
    snapshot: &mut Snapshot,
) -> Result<(), AttemptFailure> {
    let SeamInventory {
        repository_head,
        candidate_seams,
        completeness,
        config,
        consumed_sources,
    } = inventory;
    let mut bindings = Vec::new();
    let mut all_candidate_seams = Vec::new();
    if !snapshot.items.is_empty() {
        // #7292: the currentness probe used to run per bound seam inside the
        // refresh, one `git status` child each; ce154a67c made the bindings
        // actually match and turned that dead per-seam cost live on the
        // refresh path (twenty sequential children for one mid-corpus
        // refresh). The bindings now share one batched probe with the same
        // per-seam outcome.
        let mut bound_pairs: Vec<(&ClassifiedSeam, _)> = Vec::new();
        for entry in &candidate_seams {
            if let Some(item) = item_bound_by_seam(snapshot, entry, &candidate_seams) {
                bound_pairs.push((entry, item));
            }
        }
        let entry_refs: Vec<&ClassifiedSeam> =
            bound_pairs.iter().map(|(entry, _)| *entry).collect();
        let currentness =
            crate::app::repair_card_handoff::evidence_tree_currentness_batch(root, &entry_refs)
                .map_err(|error| {
                    AttemptFailure::new(
                        CODE_ANALYSIS_FAILED,
                        format!("the evidence currentness probe failed during refresh: {error}"),
                        "retry with ripr_refresh",
                    )
                })?;
        for ((entry, item), currentness) in bound_pairs.into_iter().zip(currentness) {
            bindings.push(SeamCardBinding {
                item_canonical_id: item.canonical_id.clone(),
                seam: entry.clone(),
                currentness,
            });
        }
        all_candidate_seams = candidate_seams;
    }
    // Sibling seams can share one producer shape for one finding; the shared
    // witness authority is per-seam, so the item-fan-in ambiguity is refused
    // here, once, instead of letting the read bind the first claimant.
    retain_unambiguous_item_bindings(&mut bindings);
    snapshot.card_producers = Some(SnapshotCardProducers {
        repository_head,
        bindings,
        candidate_seams: all_candidate_seams,
        completeness,
        config,
        consumed_sources,
    });
    Ok(())
}

/// The snapshot canonical item one classified seam binds, if any. The binding
/// rule is the shared card producer's own: the seam's finding under
/// [`finding_for_seam`] — the same seam↔finding join the CLI
/// `ripr agent card` handoff consumes — names the item it was projected from.
/// The seam's content-hash gap id never appears on produced findings
/// (producers mint `gap:<lang>:…` identities), so the join runs on the
/// finding identity, never on id-string equality across the two schemes
/// (#7162). Owner discrimination and the ambiguity refusal ride along from
/// the shared authority: a gap id shared with a sibling owner still never
/// credits this seam with another seam's item. Binding is not projection —
/// the item binds even when the finding projects no witness, exactly like
/// the CLI card whose witness is optional.
fn item_bound_by_seam<'a>(
    snapshot: &'a Snapshot,
    entry: &ClassifiedSeam,
    candidate_seams: &[ClassifiedSeam],
) -> Option<&'a GapItem> {
    let readiness = repair_packet_eligibility(entry).readiness;
    let hit = finding_for_seam(
        &snapshot.findings,
        entry,
        readiness.canonical_gap_id.as_deref(),
        candidate_seams,
    )?;
    snapshot.items.iter().find(|item| item.finding_id == hit.id)
}

/// Drop every binding whose item more than one seam claims. A shared
/// (file, owner, kind) shape can name one finding from two sibling seams;
/// binding either seam's card to that item would credit the wrong seam, so
/// an item with competing claims binds no seam at all — the read fails with
/// the pinned `seam_not_found`, never a cross-wired card.
fn retain_unambiguous_item_bindings(bindings: &mut Vec<SeamCardBinding>) {
    let mut claims = std::collections::HashMap::new();
    for binding in bindings.iter() {
        *claims
            .entry(binding.item_canonical_id.clone())
            .or_insert(0_usize) += 1;
    }
    bindings.retain(|binding| {
        claims
            .get(&binding.item_canonical_id)
            .is_some_and(|count| *count == 1)
    });
}

/// The typed `policy_omitted` refusal for a seam the agent policy omits, in
/// the CLI's words (`agent card seam_id <id> <reason>`) minus the root-bound
/// remedy command, which this root-relative adapter words as a repository
/// command instead (#10718).
fn policy_omitted_failure(seam_id: &str, reason: &str, closed_gap: bool) -> AttemptFailure {
    // The default policy omits `strongly_gripped` seams because the existing
    // tests already pin the change: a closed gap, not a configuration problem.
    // The typed code stays `policy_omitted` (pinned); only the words change.
    // Closed only when the ITEM's own finding is `exposed`: a weaker finding
    // bound to a strongly gripped seam is still open (typed check on the item).
    if closed_gap {
        return AttemptFailure::new(
            AgentCardRefusalKind::PolicyOmitted.as_str(),
            format!(
                "agent card seam_id {seam_id} is already gripped by existing tests: the change is already pinned and there is no repair card to read; nothing to do. The agent policy {reason}."
            ),
            "none: the gap is closed; ripr_refresh only after further edits. Change the agent policy (`ripr agent brief --seam-id <seam> --json` shows it) only to list gripped seams anyway",
        );
    }
    agent_card_failure(AgentCardError::refusal(
        AgentCardRefusalKind::PolicyOmitted,
        format!(
            "agent card seam_id {seam_id} {reason}. Inspect the agent policy with `ripr agent brief --seam-id {seam_id} --json` in the repository; re-listing cannot change this policy decision."
        ),
    ))
}

/// Why a listed item binds no card seam, answered by the same shared
/// resolver and policy `ripr agent card` / `ripr repair` use rather than a
/// bare `seam_not_found` for an id the server itself listed (#10718): a seam
/// the policy omits (an already-gripped seam) is `policy_omitted`; an item
/// the inventory resolves to no seam keeps `seam_not_found` but carries the
/// CLI's own cause text; only a seam that resolves yet cannot be joined to
/// the item (or an ambiguous join) keeps the binding-failure wording.
fn unbound_item_refusal(item: &GapItem, producers: &SnapshotCardProducers) -> AttemptFailure {
    let policy = AgentBriefPolicy::from_config(&producers.config);
    let unbound = || {
        AttemptFailure::new(
            CODE_SEAM_NOT_FOUND,
            format!(
                "no classified seam owner-discriminated binds canonical item {} in this snapshot",
                item.canonical_id
            ),
            "read the item's evidence with ripr_get_gap, or run `ripr agent card` in the repository",
        )
    };
    match resolve_repair_subject_in(
        &producers.candidate_seams,
        policy,
        &item.finding_id,
        crate::app::task_first::RefusalRoot::implicit(None),
    ) {
        RepairSubjectOutcome::Seam(seam_id) | RepairSubjectOutcome::Ineligible { seam_id, .. } => {
            producers
                .candidate_seams
                .iter()
                .find(|entry| entry.seam.id().as_str() == seam_id)
                .and_then(|entry| {
                    policy.omission_reason_for_class(entry.class, Some(entry.seam.file()))
                })
                .map_or_else(unbound, |reason| {
                    policy_omitted_failure(&seam_id, &reason, item.is_closed_gap())
                })
        }
        RepairSubjectOutcome::Unknown => agent_card_failure(AgentCardError::refusal(
            AgentCardRefusalKind::SeamNotFound,
            format!(
                "agent card cannot name a seam for canonical item {}: {}",
                item.canonical_id,
                unknown_repair_item_reason(None, &item.finding_id)
            ),
        )),
        RepairSubjectOutcome::Ambiguous { .. } => unbound(),
    }
}

/// Map one card-assembly failure onto the typed wire vocabulary. Refusal
/// kinds travel under their pinned spellings so a loop driver branches on
/// the same machine state on every transport; operational failures stay
/// `analysis_failed`, matching the other evidence tools.
fn agent_card_failure(error: AgentCardError) -> AttemptFailure {
    match error {
        AgentCardError::Refusal { kind, message } => {
            let recovery: &'static str = match kind {
                AgentCardRefusalKind::SeamNotFound => {
                    "list the current canonical ids with ripr_list_gaps, then retry"
                }
                AgentCardRefusalKind::PolicyOmitted => {
                    "the repository's agent policy omits this seam's class from agent results; inspect it with `ripr agent brief --seam-id <seam> --json` in the repository, since re-listing cannot change a policy decision"
                }
                AgentCardRefusalKind::WitnessUnavailable => {
                    "run `ripr check --format json` in the repository, then re-run ripr_refresh"
                }
                AgentCardRefusalKind::IdentityUnnameable => {
                    "run `ripr agent packet --seam-id <seam> --json` in the repository for the full evidence packet, or read the item's finding-level evidence with ripr_get_gap"
                }
                AgentCardRefusalKind::BudgetOverflow => {
                    "run `ripr agent packet --seam-id <seam> --json` in the repository for the unbounded packet; ripr_get_gap carries the finding-level evidence over MCP"
                }
                AgentCardRefusalKind::IncompleteInventory => {
                    "run `ripr agent packet --seam-id <seam> --json` in the repository for the full evidence packet, or read the item's finding-level evidence with ripr_get_gap"
                }
            };
            AttemptFailure::new(kind.as_str(), message, recovery)
        }
        AgentCardError::Operational(message) => AttemptFailure::new(
            CODE_ANALYSIS_FAILED,
            message,
            "retry with ripr_refresh; if the failure persists, run `ripr agent card` in the repository",
        ),
    }
}

impl WorkspaceSession {
    /// `ripr_get_repair_card` / `ripr://repair-card/{canonical_id}`:
    /// the same versioned repair card the CLI and standard-LSP handoffs
    /// project, bound to the committed snapshot and one canonical item. Read
    /// paths fail closed with the typed vocabulary; no fact is re-derived or
    /// upgraded, and a producer refusal never ships a weakened card.
    pub(crate) fn repair_card_document(
        &self,
        canonical_id: &str,
        requested: Option<&str>,
        root: Option<&Path>,
    ) -> Result<Value, AttemptFailure> {
        let snapshot = self.active_snapshot(requested)?;
        // #14138: a withheld owner opt-out id refuses with `owner_opt_out`.
        let item = snapshot.require_item(canonical_id)?;
        // A saved tracked-worktree snapshot serves a card only when its source
        // custody was established at refresh (#7357): the findings and the seam
        // inventory consumed the same Rust bytes. Anything else refuses with
        // the recorded cause instead of pairing two saved states.
        if snapshot.source == super::workspace::RefreshSource::Worktree
            && !matches!(
                snapshot.custody,
                super::workspace::SourceCustody::Established { .. }
            )
        {
            let reason = match &snapshot.custody {
                super::workspace::SourceCustody::NotEstablished { reason } => reason.as_str(),
                _ => "source custody was not recorded for this worktree snapshot",
            };
            return Err(agent_card_failure(AgentCardError::refusal(
                AgentCardRefusalKind::IncompleteInventory,
                format!(
                    "repair card for canonical item {} is unavailable: {}",
                    item.canonical_id,
                    super::workspace::worktree_card_withheld_detail(reason)
                ),
            )));
        }
        // A committed snapshot over uncommitted tracked edits withholds cards
        // for the same reason: the findings read HEAD, the cards live files.
        if let super::workspace::SourceCustody::CommittedOverUncommitted { reason } =
            &snapshot.custody
        {
            return Err(agent_card_failure(AgentCardError::refusal(
                AgentCardRefusalKind::IncompleteInventory,
                format!(
                    "repair card for canonical item {} is unavailable: {}",
                    item.canonical_id,
                    super::workspace::committed_card_withheld_detail(reason)
                ),
            )));
        }
        let Some(producers) = &snapshot.card_producers else {
            return Err(AttemptFailure::new(
                CODE_NO_SNAPSHOT,
                "the current snapshot carries no repair-card producers; it was committed before the card projection existed",
                "re-run ripr_refresh to commit a complete snapshot, then retry",
            ));
        };
        // The CLI refuses a card before it resolves any seam while the repo
        // seam inventory is truncated; the same shared completeness fact
        // refuses here, ahead of every binding lookup, so a truncated or
        // unverified inventory can never project `readiness.repair_ready`.
        if let Some(detail) = producers.completeness.refusal_detail() {
            return Err(agent_card_failure(AgentCardError::refusal(
                AgentCardRefusalKind::IncompleteInventory,
                format!(
                    "repair card for canonical item {} was refused: {detail}",
                    item.canonical_id
                ),
            )));
        }
        let Some(binding) = producers
            .bindings
            .iter()
            .find(|binding| binding.item_canonical_id == item.canonical_id)
        else {
            return Err(unbound_item_refusal(item, producers));
        };
        let entry = &binding.seam;
        // `ripr agent card` applies the agent policy to the seam's class
        // before it assembles a card (#5007/#7736); the same gate, the same
        // typed `policy_omitted`, refuses here (#10718).
        if let Some(reason) = AgentBriefPolicy::from_config(&producers.config)
            .omission_reason_for_class(entry.class, Some(entry.seam.file()))
        {
            return Err(policy_omitted_failure(
                entry.seam.id().as_str(),
                &reason,
                item.is_closed_gap(),
            ));
        }
        // The bind-time join is re-verified against the committed findings on
        // every read by re-running the shared bind rule itself: the retained
        // binding is honored only while this seam still binds this item. A
        // stale or owner-mismatched binding credits the seam with another
        // owner's item, so the read fails closed exactly like an unbound item
        // instead of projecting a mis-attributed card.
        let rebound = item_bound_by_seam(snapshot, entry, &producers.candidate_seams);
        if rebound.is_none_or(|bound| bound.canonical_id != item.canonical_id) {
            return Err(AttemptFailure::new(
                CODE_SEAM_NOT_FOUND,
                format!(
                    "no committed finding names canonical item {} with the bound seam's owner in this snapshot",
                    item.canonical_id
                ),
                "read the item's evidence with ripr_get_gap, or run `ripr agent card` in the repository",
            ));
        }
        let Some(root) = root else {
            return Err(AttemptFailure::new(
                CODE_WORKSPACE_UNAVAILABLE,
                "the workspace root is unavailable, so the durable attempt store cannot be read for this card",
                "restart the server with `ripr mcp --stdio --root <repository>` and retry",
            ));
        };
        verify_consumed_source_custody(root, snapshot, item, producers, entry, "repair card")?;
        // The shared per-item admission (`ripr_list_gaps` / `ripr_prepare_repair`)
        // holds a start whose inline test target has uncommitted changes
        // (#11397). The card reads that same verdict from the committed item,
        // after the drift check, so it never claims `repair_ready` where the
        // item is refused and list, prepare and card never disagree.
        if let Some(file) = item.repair_readiness.held_file.as_deref() {
            return Err(agent_card_failure(AgentCardError::refusal(
                AgentCardRefusalKind::IncompleteInventory,
                format!(
                    "repair card for canonical item {} was refused: {}. Commit or stash `{file}`, then run ripr_refresh again",
                    item.canonical_id,
                    item.repair_readiness
                        .seam_detail
                        .as_deref()
                        .unwrap_or("the shared repair gate refuses this seam")
                ),
            )));
        }
        let readiness = repair_packet_eligibility(entry).readiness;
        let seam_id = entry.seam.id().as_str().to_string();
        // The witness and finding id bind through the shared
        // owner-discriminated matcher over the committed findings — the same
        // projection the CLI gather path and the LSP consume. A missing
        // witness stays a missing witness: the card assembles its typed
        // unavailable instruction instead of inventing one.
        let (finding_id, witness) = match witness_from_findings(
            &snapshot.findings,
            entry,
            readiness.canonical_gap_id.as_deref(),
            &producers.candidate_seams,
        ) {
            Some((finding_id, witness)) => (Some(finding_id), Some(witness)),
            None => (None, None),
        };
        let finding_gap_id = bound_finding_gap_id(
            &snapshot.findings,
            entry,
            readiness.canonical_gap_id.as_deref(),
            &producers.candidate_seams,
        );
        let workspace_identity = workspace_identity_for(entry, &readiness).map_err(|message| {
            AttemptFailure::new(
                CODE_IDENTITY_UNNAMEABLE,
                message,
                "run `ripr agent packet --seam-id <seam> --json` in the repository for the full evidence packet, or read the item's finding-level evidence with ripr_get_gap",
            )
        })?;
        // The durable attempt store is filesystem state, not analysis: the
        // shared inventory re-runs live so the card's attempt block matches
        // what `ripr agent status` would report at this moment. An
        // unreadable store fails the read closed rather than projecting a
        // wrongly empty attempt state.
        let attempt = latest_attempt_for_seam(root, &seam_id).map_err(|error| {
            AttemptFailure::new(
                CODE_ANALYSIS_FAILED,
                format!("the durable attempt store could not be inventoried: {error}"),
                "run `ripr agent status` in the repository for the full diagnostic",
            )
        })?;
        let packet_json = card_packet_json(entry);
        // The display binds the portable root: the host-local checkout path
        // is intentionally not projected (ADR 0022). The display string is
        // presentation only and never execution authority.
        let next_command = agent_inspection_command_spec(AgentArtifactRoute::Packet, ".", &seam_id);
        let card = assemble_repair_card(&SeamCardFacts {
            entry,
            witness: witness.as_ref(),
            finding_id: finding_id.as_deref(),
            finding_gap_id: finding_gap_id.as_deref(),
            unreferenced_new_function:
                crate::app::repair_card_handoff::bound_finding_is_unreferenced_new_function(
                    &snapshot.findings,
                    entry,
                    readiness.canonical_gap_id.as_deref(),
                    &producers.candidate_seams,
                ),
            attempt: attempt.as_ref(),
            packet_json: &packet_json,
            repository_head: &producers.repository_head,
            workspace_identity: &workspace_identity,
            currentness: binding.currentness,
            next_command: Some(next_command),
        })
        .map_err(agent_card_failure)?;
        let card_value = serde_json::to_value(&card).map_err(|error| {
            AttemptFailure::new(
                CODE_ANALYSIS_FAILED,
                format!("serialize the repair card: {error}"),
                "retry with ripr_refresh",
            )
        })?;
        let snapshot_id = snapshot.snapshot_id.clone();
        let item_canonical_id = item.canonical_id.clone();
        let item_finding_id = item.finding_id.clone();
        let repository_head = producers.repository_head.clone();
        // The attempt link binds the durable store only: in-memory session
        // transactions never ride a card (stated in the limitations below)
        // and stay reachable through ripr_prepare_repair /
        // ripr_get_repair_attempt.
        let (durable_attempt, receipt) = match &card.attempt {
            Some(attempt) => (
                Some(format!("ripr://repair-attempt/{}", attempt.attempt_id)),
                Some(format!("ripr://receipt/{}", attempt.attempt_id)),
            ),
            None => (None, None),
        };
        // #11213: the card names CLI routes (`ripr agent packet`, `ripr
        // explain`, `ripr check --json`) that an MCP-only agent cannot run.
        // The CLI strings stay verbatim; `mcp_detail_routes` adds the MCP
        // tool carrying the finding-level detail, and a not-ready card
        // carries the finding's `missing`/`recommended_next_step`.
        let mcp_detail_routes = mcp_detail_routes(&card_value, &item_canonical_id);
        let finding_guidance =
            card_is_not_ready(&card_value).then(|| super::gaps::finding_guidance(item));
        let mut document = json!({
            "schema_version": REPAIR_CARD_SCHEMA_VERSION,
            "snapshot_id": snapshot_id,
            "requested_snapshot_id": requested,
            "item": {
                "canonical_id": item_canonical_id,
                "finding_id": item_finding_id,
            },
            "card": card_value,
            "currentness": {
                "repository_head": repository_head,
                "basis": "the analyzed head and the evidence-scope dirty-state probe bound when ripr_refresh committed this snapshot; the adapter never re-resolves git state per read, so edits after the refresh are visible only after the next one",
            },
            "claim_boundary": "One bounded repair card for one canonical item of one committed snapshot, assembled by the same shared application authority as the CLI and standard-LSP handoffs. This projection edits nothing, executes nothing, and never upgrades readiness, actionability, or currentness.",
            "limitations": [
                "the card binds the analyzed repository head and commit-time currentness of its snapshot; a HEAD move or edit after ripr_refresh changes what the CLI would bind live, so refresh again before comparing card identities across transports",
                "the next-action display binds the portable root `.` and is presentation only; the host-local root path is intentionally not projected and the display is never execution authority",
                "attempt state is re-read from the durable store at card-read time; in-memory session transactions never ride a card and stay reachable through ripr_prepare_repair / ripr_get_repair_attempt",
                "the card's seam inventory and evidence facts ran with the same resolved workspace configuration as the snapshot's findings; compare cards across transports only at equal config identity",
            ],
            "links": {
                "snapshot": format!("ripr://snapshot/{snapshot_id}"),
                "gap": format!("ripr://gap/{item_canonical_id}"),
                "repair_attempt": durable_attempt,
                "receipt": receipt,
            },
        });
        if let Some(guidance) = finding_guidance {
            document["finding_guidance"] = guidance;
        }
        if !mcp_detail_routes.is_empty() {
            document["mcp_detail_routes"] = Value::Array(mcp_detail_routes);
        }
        bounded_document(document, RECOVERY_REPAIR_TOO_LARGE)
    }
}

/// Fail-closed: only an explicit `repair_ready: true` suppresses guidance.
fn card_is_not_ready(card: &Value) -> bool {
    card.pointer("/readiness/repair_ready")
        .and_then(Value::as_bool)
        != Some(true)
}

/// The CLI routes a card names whose finding-level detail `ripr_get_gap`
/// carries (evidence, related tests, `missing`, `recommended_next_step`).
/// `ripr_get_gap` is not the unbounded agent packet; the CLI route string is
/// preserved unchanged for that.
fn mcp_detail_routes(card: &Value, canonical_id: &str) -> Vec<Value> {
    let mut cli_routes: Vec<&str> = Vec::new();
    if let Some(route) = card
        .pointer("/canonical_next_action/stop/detail_route")
        .and_then(Value::as_str)
    {
        cli_routes.push(route);
    }
    if let Some(references) = card.get("detail_references").and_then(Value::as_array) {
        cli_routes.extend(
            references
                .iter()
                .filter_map(|reference| reference.get("route").and_then(Value::as_str)),
        );
    }
    let mut seen = std::collections::BTreeSet::new();
    cli_routes
        .into_iter()
        .filter(|route| {
            route.starts_with("ripr agent packet")
                || route.starts_with("ripr explain")
                || route.starts_with("ripr check")
        })
        .filter(|route| seen.insert(*route))
        .map(|route| {
            json!({
                "cli_route": route,
                "mcp_tool": "ripr_get_gap",
                "canonical_id": canonical_id,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    /// Closed gap: the card says "nothing to do" only when the caller's typed
    /// `GapItem::is_closed_gap` holds; the pinned `policy_omitted` code never
    /// changes and every other case keeps the policy wording.
    #[test]
    fn policy_omitted_says_nothing_to_do_only_for_a_closed_gap() {
        let reason =
            "is configured off for strongly_gripped seams and is not included in agent results";
        let closed = policy_omitted_failure("seam-a", reason, true);
        assert_eq!(closed.code, "policy_omitted");
        assert!(
            closed.detail.contains("already gripped"),
            "{}",
            closed.detail
        );
        assert!(closed.detail.contains("nothing to do"), "{}", closed.detail);
        assert!(closed.recovery.starts_with("none: the gap is closed"));
        // Negative control: the same strongly_gripped reason for an item that
        // is not a closed gap (weaker class, or exposed but refused for
        // another cause) keeps the policy wording.
        let open = policy_omitted_failure("seam-a", reason, false);
        assert_eq!(open.code, "policy_omitted");
        assert!(!open.detail.contains("nothing to do"), "{}", open.detail);
        assert!(
            open.recovery.contains("inspect it with"),
            "{}",
            open.recovery
        );
    }

    /// The card's gate is the list's gate: `exposed` AND already gripped.
    #[test]
    fn closed_gap_needs_exposed_and_seam_already_gripped() -> Result<(), String> {
        let gap = |class: &str, code: Option<&'static str>| -> Result<bool, String> {
            let mut item =
                GapItem::from_finding(&crate::mcp::gaps::test_finding()?, Path::new("."))?;
            item.class = class.to_string();
            item.repair_readiness.ineligibility = code;
            Ok(item.is_closed_gap())
        };
        let gripped = Some(crate::mcp::repair_admission::SEAM_ALREADY_GRIPPED);
        assert!(gap("exposed", gripped)?);
        assert!(!gap("weakly_exposed", gripped)?);
        assert!(!gap(
            "exposed",
            Some(crate::mcp::repair_admission::SEAM_INVENTORY_TRUNCATED)
        )?);
        assert!(!gap(
            "exposed",
            Some(crate::mcp::repair_admission::SEAM_WORKTREE_SOURCE)
        )?);
        assert!(!gap("exposed", None)?);
        Ok(())
    }

    use super::*;
    use crate::analysis::seams::{
        ExpectedSink, RepoSeam, RequiredDiscriminator, SeamGripClass, SeamKind,
    };
    use crate::analysis::test_grip_evidence::{
        RelatedTestGrip, TestGripEvidence, TestTargetEvidence,
    };
    use crate::analysis_outcome::{AnalysisOutcome, AnalysisOutcomeCounts, AnalysisOutcomeKind};
    use crate::domain::{
        Confidence, ExposureClass, FindingCanonicalGap, OracleKind, OracleStrength,
    };
    use crate::mcp::workspace::CODE_ITEM_NOT_FOUND;
    use std::path::PathBuf;
    use std::sync::Arc;

    fn stage(state: crate::domain::StageState) -> crate::domain::StageEvidence {
        crate::domain::StageEvidence::new(state, Confidence::Medium, "test stage")
    }

    /// The same weakly-gripped predicate-boundary fixture shape the shared
    /// handoff tests build: candidate-current grip with a failed
    /// discriminate stage, so the readiness gate stays closed. One
    /// directly-related strong test carries fixture test-target evidence so
    /// the portable workspace identity resolves exactly like a live seam.
    fn weakly_gripped_entry() -> ClassifiedSeam {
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
        ClassifiedSeam {
            seam,
            evidence: TestGripEvidence {
                seam_id,
                related_tests: vec![Arc::new(RelatedTestGrip {
                    assertion_targets_non_function: None,
                    test_name: "discounted_total_boundary".to_string(),
                    file: PathBuf::from("tests/pricing.rs"),
                    line: 12,
                    test_target: Some(TestTargetEvidence::fixture(
                        "discounted_total_boundary",
                        Path::new("tests/pricing.rs"),
                        12,
                    )),
                    oracle_kind: OracleKind::ExactValue,
                    oracle_strength: OracleStrength::Strong,
                    evidence_summary: "asserts the discounted total".to_string(),
                    relation_reason: crate::domain::RelationReason::DirectOwnerCall,
                    relation_confidence: crate::domain::RelationConfidence::High,
                })],
                reach: stage(crate::domain::StageState::Yes),
                unresolved_reach_limit: None,
                activate: stage(crate::domain::StageState::Yes),
                propagate: stage(crate::domain::StageState::Yes),
                observe: stage(crate::domain::StageState::Yes),
                discriminate: stage(crate::domain::StageState::No),
                observed_values: Vec::new(),
                missing_discriminators: Vec::new(),
                statically_contradicted_related_tests: 0,
                new_test_target: None,
            },
            class: SeamGripClass::WeaklyGripped,
        }
    }

    fn output(findings: &[crate::domain::Finding]) -> Result<crate::app::CheckOutput, String> {
        let outcome = AnalysisOutcome::new(
            AnalysisOutcomeKind::CompleteWithFindings,
            Default::default(),
            AnalysisOutcomeCounts {
                changed_file_count: 1,
                changed_line_count: 2,
                candidate_line_count: 2,
                probe_count: 2,
                finding_count: findings.len() as u64,
            },
            Vec::new(),
        )?;
        Ok(crate::app::CheckOutput {
            value_origins: Default::default(),
            schema_version: crate::app::CHECK_OUTPUT_SCHEMA_VERSION.to_string(),
            harness_projections: Vec::new(),
            tool: "ripr".to_string(),
            mode: crate::app::Mode::Draft,
            root: PathBuf::from("."),
            base: None,
            analysis_outcome: Some(outcome),
            summary: crate::domain::Summary::default(),
            findings: findings.to_vec(),
            preview_language_advisories: Vec::new(),
            language_runs: Vec::new(),
            no_scope_provided: false,
            unanalyzed_working_tree: false,
            untracked_working_tree_source_paths: Vec::new(),
            ignored_working_tree_source_paths: Vec::new(),
            unlinked_python_tests: None,
            owner_opt_outs: Vec::new(),
            suppression: None,
            partial_scope: None,
            file_fact_cache: None,

            analyzed_revisions: None,
        })
    }

    /// One snapshot whose single item and retained finding are the shared
    /// gaps test finding, with the card producers injected directly — no
    /// analysis, git, or inventory runs in these tests.
    fn session_with_card_producers(
        binding: Option<SeamCardBinding>,
    ) -> Result<WorkspaceSession, String> {
        session_with_completeness(
            binding,
            crate::mcp::repair_admission::InventoryCompleteness::Complete,
        )
    }

    fn session_with_completeness(
        binding: Option<SeamCardBinding>,
        completeness: crate::mcp::repair_admission::InventoryCompleteness,
    ) -> Result<WorkspaceSession, String> {
        let output = output(std::slice::from_ref(&super::super::gaps::test_finding()?))?;
        let mut snapshot = Snapshot::from_output(&output, Some("root:sha256:a"))
            .map_err(|failure| failure.detail)?;
        let candidate_seams = binding
            .as_ref()
            .map(|b| vec![b.seam.clone()])
            .unwrap_or_default();
        snapshot.card_producers = Some(SnapshotCardProducers {
            config: RiprConfig::default(),
            consumed_sources: Default::default(),
            repository_head: "abc123".to_string(),
            bindings: binding.into_iter().collect(),
            candidate_seams,
            completeness,
        });
        Ok(WorkspaceSession {
            in_flight: false,
            last_good: Some(Arc::new(snapshot)),
            last_failure: None,
            workspace_failure: None,
            repairs: std::collections::BTreeMap::new(),
            superseded_attempts: std::collections::BTreeMap::new(),
            desired_base: None,
            desired_source: Default::default(),
            desired_source_defaulted: false,
            superseded_order: std::collections::VecDeque::new(),
        })
    }

    fn session_with_finding_and_binding(
        finding: crate::domain::Finding,
        binding: SeamCardBinding,
    ) -> Result<WorkspaceSession, String> {
        let output = output(std::slice::from_ref(&finding))?;
        let mut snapshot = Snapshot::from_output(&output, Some("root:sha256:a"))
            .map_err(|failure| failure.detail)?;
        let candidate_seams = vec![binding.seam.clone()];
        snapshot.card_producers = Some(SnapshotCardProducers {
            config: RiprConfig::default(),
            consumed_sources: Default::default(),
            repository_head: "abc123".to_string(),
            bindings: vec![binding],
            candidate_seams,
            completeness: crate::mcp::repair_admission::InventoryCompleteness::Complete,
        });
        Ok(WorkspaceSession {
            in_flight: false,
            last_good: Some(Arc::new(snapshot)),
            last_failure: None,
            workspace_failure: None,
            repairs: std::collections::BTreeMap::new(),
            superseded_attempts: std::collections::BTreeMap::new(),
            desired_base: None,
            desired_source: Default::default(),
            desired_source_defaulted: false,
            superseded_order: std::collections::VecDeque::new(),
        })
    }

    fn binding_for(entry: &ClassifiedSeam, item_canonical_id: &str) -> SeamCardBinding {
        SeamCardBinding {
            item_canonical_id: item_canonical_id.to_string(),
            seam: entry.clone(),
            currentness: RepairCardSnapshotCurrentness::Current,
        }
    }

    fn temp_root() -> Result<PathBuf, String> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| format!("clock: {error}"))?
            .as_nanos();
        Ok(std::env::temp_dir().join(format!("ripr-mcp-repair-card-{nanos}")))
    }

    /// A committed repository whose one production file holds a boundary seam.
    fn refresh_repo() -> Result<PathBuf, String> {
        let root = temp_root()?;
        std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        std::fs::write(
            root.join("src/foo.rs"),
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }\n",
        )
        .map_err(|error| error.to_string())?;
        let git = crate::testing::fixture_git::fixture_git_ok;
        git(&root, &["init", "-q"])?;
        git(
            &root,
            &["config", "user.email", "ripr-test@example.invalid"],
        )?;
        git(&root, &["config", "user.name", "RIPR Test"])?;
        git(&root, &["add", "."])?;
        git(&root, &["commit", "-q", "--no-gpg-sign", "-m", "fixture"])?;
        Ok(root)
    }

    fn refresh_completeness(
        root: &Path,
    ) -> Result<super::super::repair_admission::InventoryCompleteness, String> {
        let mut finding = super::super::gaps::test_finding()?;
        finding.probe.location.file = root.join("src/foo.rs");
        let inventory = gather_seam_inventory(root, &RiprConfig::default(), &[finding])
            .map_err(|failure| format!("refresh inventory failed: {}", failure.code))?;
        Ok(inventory.completeness)
    }

    /// #13340: a refresh whose scoped evidence pass failed closed (the
    /// shared-table warm panicked) must not report a complete inventory; the
    /// healthy control on a separate root stays complete.
    #[test]
    fn failed_evidence_warm_makes_the_refresh_inventory_unverified() -> Result<(), String> {
        use super::super::repair_admission::InventoryCompleteness;
        use crate::analysis::test_grip_evidence::WarmPanicGuard;
        let control = refresh_repo()?;
        let healthy = refresh_completeness(&control);
        let _ = std::fs::remove_dir_all(&control);
        assert_eq!(healthy?, InventoryCompleteness::Complete);

        for point in [1, 2] {
            let root = refresh_repo()?;
            let armed = {
                let _armed = WarmPanicGuard::arm(point);
                refresh_completeness(&root)
            };
            let _ = std::fs::remove_dir_all(&root);
            match armed? {
                InventoryCompleteness::Unverified(detail) => assert!(
                    detail.contains("seam evidence pass failed"),
                    "arm({point}): {detail}"
                ),
                other => return Err(format!("arm({point}) must be Unverified: {other:?}")),
            }
        }
        Ok(())
    }

    #[test]
    fn inventory_changed_files_keep_the_relative_wire_spelling() -> Result<(), String> {
        // The inventory corpus is bare workspace-relative, so changed scope
        // must be too: joining the root would absolutize the scope and lose
        // every changed seam. An in-root item normalizes the `./` wire
        // prefix away; an out-of-root item keeps its absolute fallback
        // spelling.
        let root = temp_root()?;
        let mut inside = super::super::gaps::test_finding()?;
        inside.probe.location.file = root.join("src/lib.rs");
        let mut outside = super::super::gaps::test_finding()?;
        outside.probe.location.file = std::env::temp_dir().join("ripr-card-scope-elsewhere/lib.rs");

        let changed = inventory_changed_files(&root, &[inside, outside]);
        if changed.first().map(PathBuf::as_path) != Some(Path::new("src/lib.rs")) {
            return Err(format!("in-root scope must stay relative: {changed:?}"));
        }
        if changed.get(1).is_none_or(|path| !path.is_absolute()) {
            return Err(format!("out-of-root scope must stay absolute: {changed:?}"));
        }
        Ok(())
    }

    #[test]
    fn inventory_changed_files_decode_the_stable_wire_escaping() -> Result<(), String> {
        // GapItem.file carries stable-path encoding (`%` as `%25`), while
        // the inventory corpus holds raw workspace-relative spellings: the
        // scope boundary must decode, or the %-named seam drops out of card
        // scope (#6874). The wire spelling itself stays encoded.
        let root = temp_root()?;
        let mut finding = super::super::gaps::test_finding()?;
        finding.probe.location.file = root.join("pricing_%FF.rs");
        let item = GapItem::from_finding(&finding, &root)?;
        if item.file != "pricing_%25FF.rs" {
            return Err(format!("wire spelling must stay encoded: {}", item.file));
        }
        let changed = inventory_changed_files(&root, std::slice::from_ref(&finding));
        if changed.first().map(PathBuf::as_path) != Some(Path::new("pricing_%FF.rs")) {
            return Err(format!(
                "scope must decode to the corpus spelling: {changed:?}"
            ));
        }
        Ok(())
    }

    #[test]
    fn guidance_is_withheld_only_for_an_explicitly_ready_card() {
        // Negative control: a ready card carries no finding_guidance.
        assert!(!card_is_not_ready(
            &json!({ "readiness": { "repair_ready": true } })
        ));
        // Not ready, false, or malformed readiness all keep guidance (fail-closed).
        assert!(card_is_not_ready(
            &json!({ "readiness": { "repair_ready": false } })
        ));
        assert!(card_is_not_ready(&json!({ "readiness": {} })));
        assert!(card_is_not_ready(&json!({})));
        // mcp_detail_routes is independent of readiness: a ready card that
        // names a CLI route still gets its MCP twin.
        let ready = json!({
            "readiness": { "repair_ready": true },
            "detail_references": [{ "route": "ripr explain probe:x" }],
        });
        assert_eq!(mcp_detail_routes(&ready, "gap:x").len(), 1);
    }

    #[test]
    fn mcp_detail_routes_twin_only_cli_routes_once() {
        let card = json!({
            "canonical_next_action": { "stop": { "detail_route": "ripr agent packet --seam-id s --json" } },
            "detail_references": [
                { "route": "ripr agent packet --seam-id s --json" },
                { "route": "ripr explain probe:x" },
                { "route": null },
                { "route": "cargo test" },
            ],
        });
        let routes = mcp_detail_routes(&card, "gap:x");
        let cli: Vec<&str> = routes
            .iter()
            .filter_map(|r| r.get("cli_route").and_then(Value::as_str))
            .collect();
        assert_eq!(
            cli,
            [
                "ripr agent packet --seam-id s --json",
                "ripr explain probe:x"
            ]
        );
        assert!(
            routes
                .iter()
                .all(|r| r["mcp_tool"] == "ripr_get_gap" && r["canonical_id"] == "gap:x")
        );
        // Negative control: a card that names no CLI route gains no twin.
        assert!(mcp_detail_routes(&json!({ "detail_references": [] }), "gap:x").is_empty());
    }

    #[test]
    fn repair_card_resource_uri_parsing_is_strict() {
        assert_eq!(
            repair_card_resource_id("ripr://repair-card/gap:test:1"),
            Some("gap:test:1")
        );
        // #5268 review: a producer canonical id embeds a workspace-relative
        // path, so the suffix is read whole and a nested id must resolve.
        assert_eq!(
            repair_card_resource_id(
                "ripr://repair-card/gap:rust:src/lib.rs:discount:predicate_boundary:predicate:amount==fee"
            ),
            Some("gap:rust:src/lib.rs:discount:predicate_boundary:predicate:amount==fee")
        );
        // #9895: one trailing slash normalizes away; a second one misses.
        assert_eq!(
            repair_card_resource_id("ripr://repair-card/gap:test:1/"),
            Some("gap:test:1")
        );
        assert_eq!(
            repair_card_resource_id("ripr://repair-card/gap:test:1//"),
            None
        );
        assert_eq!(repair_card_resource_id("ripr://repair-card//"), None);
        for other in [
            "ripr://workspace/status",
            "ripr://repair-card/",
            "ripr://gap/gap:test:1",
            "https://example.com/repair-card/x",
        ] {
            assert_eq!(repair_card_resource_id(other), None, "{other}");
        }
    }

    #[test]
    fn card_read_fails_closed_on_every_missing_producer_fact() -> Result<(), String> {
        // No snapshot at all.
        let empty = WorkspaceSession::default();
        match empty.repair_card_document("gap:any", None, None) {
            Ok(value) => return Err(format!("no_snapshot expected: {value}")),
            Err(failure) if failure.code == CODE_NO_SNAPSHOT => {}
            Err(failure) => return Err(format!("unexpected code: {}", failure.code)),
        }
        // Snapshot without bound card producers (committed by a refresh that
        // predates the card projection).
        let output = output(std::slice::from_ref(&super::super::gaps::test_finding()?))?;
        let snapshot = Snapshot::from_output(&output, Some("root:sha256:a"))
            .map_err(|failure| failure.detail)?;
        let legacy = WorkspaceSession {
            last_good: Some(Arc::new(snapshot)),
            ..WorkspaceSession::default()
        };
        match legacy.repair_card_document("gap:test:1", None, None) {
            Ok(value) => return Err(format!("producer-less snapshot must fail closed: {value}")),
            Err(failure) if failure.code == CODE_NO_SNAPSHOT => {}
            Err(failure) => return Err(format!("unexpected code: {}", failure.code)),
        }
        // Producers present but no seam binds the item.
        let unbound = session_with_card_producers(None)?;
        match unbound.repair_card_document("gap:test:1", None, Some(Path::new("."))) {
            Ok(value) => return Err(format!("unbound item must fail closed: {value}")),
            Err(failure) if failure.code == CODE_SEAM_NOT_FOUND => {}
            Err(failure) => return Err(format!("unexpected code: {}", failure.code)),
        }
        // Unknown item identity.
        match unbound.repair_card_document("gap:missing", None, None) {
            Ok(value) => return Err(format!("unknown item must fail closed: {value}")),
            Err(failure) if failure.code == CODE_ITEM_NOT_FOUND => {}
            Err(failure) => return Err(format!("unexpected code: {}", failure.code)),
        }
        Ok(())
    }

    #[test]
    fn card_read_refuses_truncated_or_unverified_inventory() -> Result<(), String> {
        use crate::mcp::repair_admission::InventoryCompleteness;
        // #9231: even with the item bound to a seam, a truncated or
        // unverifiable repo inventory refuses with `incomplete_inventory`
        // (the `ripr agent card` kind), ahead of the binding lookup.
        for completeness in [
            InventoryCompleteness::Truncated {
                analyzed: 1,
                total: 5,
            },
            InventoryCompleteness::Unverified("inventory failed".to_string()),
        ] {
            let session = session_with_completeness(None, completeness.clone())?;
            match session.repair_card_document("gap:test:1", None, Some(Path::new("."))) {
                Ok(value) => return Err(format!("{completeness:?} must refuse: {value}")),
                Err(failure) if failure.code == CODE_INCOMPLETE_INVENTORY => {}
                Err(failure) => return Err(format!("unexpected code: {}", failure.code)),
            }
        }
        Ok(())
    }

    #[test]
    fn stale_snapshot_and_in_flight_read_fail_closed() -> Result<(), String> {
        let session = session_with_card_producers(None)?;
        match session.repair_card_document("gap:test:1", Some("snapshot:sha256:old"), None) {
            Ok(value) => return Err(format!("stale snapshot must fail closed: {value}")),
            Err(failure) if failure.code == super::super::workspace::CODE_STALE_SNAPSHOT => {}
            Err(failure) => return Err(format!("unexpected code: {}", failure.code)),
        }
        let in_flight = WorkspaceSession {
            in_flight: true,
            ..WorkspaceSession::default()
        };
        match in_flight.repair_card_document("gap:test:1", None, None) {
            Ok(value) => return Err(format!("in-flight read must fail closed: {value}")),
            Err(failure) if failure.code == super::super::workspace::CODE_ANALYSIS_IN_FLIGHT => {}
            Err(failure) => return Err(format!("unexpected code: {}", failure.code)),
        }
        Ok(())
    }

    #[test]
    fn witness_bound_card_projects_the_shared_handoff_card() -> Result<(), String> {
        let entry = weakly_gripped_entry();
        // The finding carries the seam's own producer gap identity, so the
        // shared owner-discriminated matcher binds the witness.
        let canonical_id = repair_packet_eligibility(&entry)
            .readiness
            .canonical_gap_id
            .clone()
            .ok_or_else(|| "fixture seam must name a canonical gap".to_string())?;
        let mut finding = super::super::gaps::test_finding()?;
        let base = finding
            .canonical_gap
            .take()
            .ok_or_else(|| "fixture finding lost its gap".to_string())?;
        finding.canonical_gap = Some(FindingCanonicalGap {
            id: canonical_id.clone(),
            owner: entry.seam.owner().to_string(),
            ..base
        });
        let session =
            session_with_finding_and_binding(finding, binding_for(&entry, &canonical_id))?;
        // The durable attempt store read needs a real directory; an empty
        // temp root inventories as zero attempts.
        let root = temp_root()?;
        std::fs::create_dir_all(&root).map_err(|error| format!("create temp root: {error}"))?;
        let read = session.repair_card_document(&canonical_id, None, Some(&root));
        std::fs::remove_dir_all(&root).map_err(|error| format!("clean temp root: {error}"))?;
        let document = read.map_err(|failure| failure.detail)?;
        if document.pointer("/schema_version").and_then(Value::as_str)
            != Some(REPAIR_CARD_SCHEMA_VERSION)
        {
            return Err(format!("card document lost its schema: {document}"));
        }
        if document
            .pointer("/card/schema_version")
            .and_then(Value::as_str)
            != Some(crate::domain::REPAIR_CARD_SCHEMA_VERSION)
        {
            return Err("the projected card must keep the repair_card.v1 schema".to_string());
        }
        if document
            .pointer("/card/subject/seam_id")
            .and_then(Value::as_str)
            != Some(entry.seam.id().as_str())
        {
            return Err("the card subject must name the bound seam".to_string());
        }
        if document
            .pointer("/card/subject/finding_id")
            .and_then(Value::as_str)
            != Some("finding:test:1")
        {
            return Err("the witness-bound card must name the finding identity".to_string());
        }
        // #11213: the not-ready card carries the finding's own guidance, equal
        // to what ripr_get_gap serves, and names the MCP tool beside every
        // CLI route without rewriting the CLI string.
        let guidance = document
            .get("finding_guidance")
            .ok_or_else(|| format!("a not-ready card must carry finding_guidance: {document}"))?;
        if guidance.pointer("/gap_route/tool").and_then(Value::as_str) != Some("ripr_get_gap") {
            return Err(format!("guidance must route to ripr_get_gap: {guidance}"));
        }
        let gap = session.get_gap(&canonical_id, None).map_err(|f| f.detail)?;
        for field in ["missing", "recommended_next_step"] {
            let served = gap.pointer(&format!("/item/{field}"));
            if served.is_none() || guidance.get(field) != served {
                return Err(format!(
                    "guidance {field} must equal ripr_get_gap: {guidance} vs {served:?}"
                ));
            }
        }
        let routes = document
            .get("mcp_detail_routes")
            .and_then(Value::as_array)
            .ok_or_else(|| format!("CLI-only detail routes need MCP twins: {document}"))?;
        let stop_route = document
            .pointer("/card/canonical_next_action/stop/detail_route")
            .and_then(Value::as_str);
        if let Some(stop_route) = stop_route
            && !routes
                .iter()
                .any(|r| r.get("cli_route").and_then(Value::as_str) == Some(stop_route))
        {
            return Err(format!("stop route lacks its MCP twin: {routes:?}"));
        }
        // The weakly-gripped fixture never exposes a route: the gate stays
        // closed and the wire card carries the typed none, never a weakened
        // or invented next action.
        if document.pointer("/card/next_action") != Some(&Value::Null) {
            return Err("a gated route must project next_action null".to_string());
        }
        if document
            .pointer("/currentness/repository_head")
            .and_then(Value::as_str)
            != Some("abc123")
        {
            return Err("the card must bind the analyzed snapshot head".to_string());
        }
        let snapshot_link = document
            .pointer("/links/snapshot")
            .and_then(Value::as_str)
            .ok_or_else(|| "the card document lost its snapshot link".to_string())?;
        if !snapshot_link.starts_with("ripr://snapshot/snapshot:sha256:") {
            return Err(format!("snapshot link drifted: {snapshot_link}"));
        }
        let references = document
            .pointer("/card/detail_references")
            .and_then(Value::as_array)
            .ok_or_else(|| "card lost its detail references".to_string())?;
        if references.len() != 9 {
            return Err(format!(
                "the wire card must route all nine evidence families, got {}",
                references.len()
            ));
        }
        Ok(())
    }

    #[test]
    fn refusal_kinds_travel_under_their_pinned_wire_spellings() -> Result<(), String> {
        let cases = [
            (
                AgentCardError::refusal(
                    AgentCardRefusalKind::SeamNotFound,
                    "seam missing".to_string(),
                ),
                CODE_SEAM_NOT_FOUND,
            ),
            (
                AgentCardError::refusal(
                    AgentCardRefusalKind::IdentityUnnameable,
                    "no portable identity".to_string(),
                ),
                CODE_IDENTITY_UNNAMEABLE,
            ),
            (
                AgentCardError::refusal(
                    AgentCardRefusalKind::BudgetOverflow,
                    "card exceeded its budget".to_string(),
                ),
                CODE_BUDGET_OVERFLOW,
            ),
            (
                AgentCardError::refusal(
                    AgentCardRefusalKind::IncompleteInventory,
                    "the candidate inventory was truncated".to_string(),
                ),
                // A truncated or unverified repo-wide seam inventory raises
                // this refusal on the card read (#9231); a kind must map to
                // the same machine state on every transport.
                CODE_INCOMPLETE_INVENTORY,
            ),
            (
                AgentCardError::operational("the producer could not complete".to_string()),
                CODE_ANALYSIS_FAILED,
            ),
        ];
        for (error, expected) in cases {
            let failure = agent_card_failure(error);
            if failure.code != expected {
                return Err(format!(
                    "expected {expected}, got {} ({})",
                    failure.code, failure.detail
                ));
            }
            if failure.detail.is_empty() || failure.recovery.is_empty() {
                return Err("typed failures must carry detail and recovery".to_string());
            }
        }
        Ok(())
    }

    /// #15240: the rendered recommendation is stable path text, so a selected
    /// test named `tests/pric%ing.rs` renders as `tests/pric%25ing.rs`. The
    /// custody list must hold the native spelling only: an edit to an
    /// unrelated captured file literally named `tests/pric%25ing.rs` is not a
    /// drift (control), while an edit to the selected test is.
    #[test]
    fn custody_paths_decode_a_percent_named_recommendation() -> Result<(), String> {
        use crate::output::agent_seam_packets::{
            TASK_WRITE_TARGETED_TEST, recommended_test_for, task_for,
        };
        let selected = "tests/pric%ing.rs";
        let unrelated = "tests/pric%25ing.rs";
        let mut entry = weakly_gripped_entry();
        // Make the seam actionable, the shape the packet producer's own
        // targeted-test fixture uses: a free owner call, a passing
        // discriminate stage with an observed value, and one missing
        // equality-boundary discriminator.
        entry.seam = entry
            .seam
            .clone()
            .with_owner_call(crate::analysis::seams::OwnerCallShape::Free);
        entry.evidence.discriminate = stage(crate::domain::StageState::Yes);
        entry.evidence.observed_values = vec![
            crate::domain::ValueFact {
                line: 12,
                text: "discounted_total(50, 100)".to_string(),
                value: "50".to_string(),
                context: crate::domain::ValueContext::FunctionArgument,
            }
            .into(),
        ];
        entry.evidence.missing_discriminators = vec![crate::domain::MissingDiscriminatorFact {
            value: "discount_threshold (equality boundary)".to_string(),
            reason: "observed values do not include the equality-boundary case".to_string(),
            flow_sink: None,
            shape: crate::domain::DiscriminatorShape::Other,
            drafted_boundary: None,
        }];
        let grip = entry
            .evidence
            .related_tests
            .first_mut()
            .and_then(Arc::get_mut)
            .ok_or("fixture related test must be uniquely owned")?;
        grip.file = PathBuf::from(selected);
        grip.test_target = Some(TestTargetEvidence::fixture(
            "discounted_total_boundary",
            Path::new(selected),
            12,
        ));
        // Preconditions: the recommendation branch runs and renders the
        // encoded spelling, so the collision this test guards is real.
        if task_for(&entry) != TASK_WRITE_TARGETED_TEST {
            return Err(format!(
                "fixture must route a targeted test, got {}",
                task_for(&entry)
            ));
        }
        let rendered = recommended_test_for(&entry).file;
        if rendered != unrelated {
            return Err(format!(
                "fixture recommendation must render {unrelated}, got {rendered}"
            ));
        }
        let paths = crate::app::repair_card_handoff::evidence_probe_paths(&entry);
        let expected = vec![PathBuf::from("src/pricing.rs"), PathBuf::from(selected)];
        if paths != expected {
            return Err(format!(
                "custody paths must keep native spellings, got {paths:?}"
            ));
        }
        let mut consumed = crate::analysis::consumed_source::ConsumedRustSources::default();
        consumed.record(Path::new("src/pricing.rs"), Some(b"fn a() {}\n"));
        consumed.record(Path::new(selected), Some(b"fn t() {}\n"));
        consumed.record(Path::new(unrelated), Some(b"fn u() {}\n"));
        fn read(edited: &'static str) -> impl FnMut(&Path) -> Option<Vec<u8>> {
            move |path: &Path| {
                let text = path.to_str()?;
                Some(match text {
                    "src/pricing.rs" => b"fn a() {}\n".to_vec(),
                    _ if text == edited => b"edited\n".to_vec(),
                    "tests/pric%ing.rs" => b"fn t() {}\n".to_vec(),
                    "tests/pric%25ing.rs" => b"fn u() {}\n".to_vec(),
                    _ => return None,
                })
            }
        }
        if let Some(drift) =
            consumed.first_drift(paths.iter().map(PathBuf::as_path), read(unrelated))
        {
            return Err(format!(
                "an edit to the unrelated file must not block the card: {}",
                drift.describe()
            ));
        }
        if consumed
            .first_drift(paths.iter().map(PathBuf::as_path), read(selected))
            .is_none()
        {
            return Err("an edit to the selected test must be a custody drift".to_string());
        }
        Ok(())
    }

    /// #15240: preparing a bound item also checks the item's own file and its
    /// fix-site file, which the seam's evidence files need not include. Here
    /// the fix site (`tests/checkout.rs`) is not one of the seam's evidence
    /// files (`src/pricing.rs`, `tests/pricing.rs`); unchanged bytes prepare
    /// the ready transaction (control), changed bytes are refused as stale.
    #[test]
    fn prepare_checks_a_bound_item_fix_site_outside_the_seam_evidence() -> Result<(), String> {
        let dir = temp_root()?;
        std::fs::create_dir_all(dir.join("src")).map_err(|error| error.to_string())?;
        std::fs::create_dir_all(dir.join("tests")).map_err(|error| error.to_string())?;
        std::fs::write(dir.join("src/lib.rs"), b"fn a() {}\n")
            .map_err(|error| error.to_string())?;
        let fix = dir.join("tests/checkout.rs");
        std::fs::write(&fix, b"fn t() {}\n").map_err(|error| error.to_string())?;
        let entry = weakly_gripped_entry();
        if crate::app::repair_card_handoff::evidence_probe_paths(&entry)
            .iter()
            .any(|path| path == Path::new("tests/checkout.rs"))
        {
            return Err("fixture fix site must lie outside the seam evidence".to_string());
        }
        let mut session = crate::mcp::repair::tests::session_with(
            &[super::super::gaps::test_finding()?],
            "root:sha256:a",
        )?;
        let snapshot = session
            .last_good
            .as_mut()
            .and_then(Arc::get_mut)
            .ok_or("fixture snapshot must be uniquely owned")?;
        let fix_site = snapshot
            .require_item("gap:test:1")
            .map_err(|failure| failure.detail)?
            .repair_readiness
            .fix_site
            .as_ref()
            .map(|site| site.file.clone());
        if fix_site.as_deref() != Some("tests/checkout.rs") {
            return Err(format!("fixture fix site moved: {fix_site:?}"));
        }
        // The item file is captured too: a bound item's own file with no
        // digest is refused as not verifiable, which would mask the control.
        let mut consumed = crate::analysis::consumed_source::ConsumedRustSources::default();
        consumed.record(Path::new("src/lib.rs"), Some(b"fn a() {}\n"));
        consumed.record(Path::new("tests/checkout.rs"), Some(b"fn t() {}\n"));
        snapshot.card_producers = Some(SnapshotCardProducers {
            config: RiprConfig::default(),
            consumed_sources: consumed,
            repository_head: "abc123".to_string(),
            bindings: vec![binding_for(&entry, "gap:test:1")],
            candidate_seams: vec![entry.clone()],
            completeness: crate::mcp::repair_admission::InventoryCompleteness::Complete,
        });
        let prepare = |session: &mut WorkspaceSession| {
            session.prepare_repair("gap:test:1", None, Some("root:sha256:a"), Some(&dir))
        };
        // Control: the unchanged tree mints the ready transaction.
        let control = prepare(&mut session)
            .map_err(|failure| format!("unchanged bound item must prepare: {}", failure.detail))?;
        if control.pointer("/repair_packet_ready") != Some(&serde_json::Value::Bool(true))
            || control.pointer("/attempt/attempt_id").is_none()
        {
            return Err(format!("unchanged bound item must be ready: {control}"));
        }
        std::fs::write(&fix, b"fn changed() {}\n").map_err(|error| error.to_string())?;
        let result = prepare(&mut session);
        std::fs::remove_dir_all(&dir).map_err(|error| error.to_string())?;
        match result {
            Err(failure)
                if failure.code == CODE_STALE_SNAPSHOT
                    && failure.detail.contains("tests/checkout.rs") =>
            {
                Ok(())
            }
            other => Err(format!("changed bound fix site must be stale: {other:?}")),
        }
    }

    /// #15908/#15240: a rendered item or fix-site spelling converts to the
    /// native digest key without folding a Unix file-name backslash into a
    /// separator; `%5C` decodes to that byte, and a `./` prefix is dropped.
    #[test]
    fn native_item_path_keeps_a_unix_backslash_file_name_byte() -> Result<(), String> {
        let cases: [(&str, &str); 3] = [
            ("./src/lib.rs", "src/lib.rs"),
            (
                "src/a%5Cb.rs",
                if cfg!(windows) {
                    "src/a/b.rs"
                } else {
                    "src/a\\b.rs"
                },
            ),
            ("src/discount%25.rs", "src/discount%.rs"),
        ];
        for (rendered, native) in cases {
            if native_item_path(rendered) != Path::new(native) {
                return Err(format!(
                    "{rendered}: expected {native}, got {}",
                    native_item_path(rendered).display()
                ));
            }
        }
        if cfg!(unix) && native_item_path("src\\lib.rs") == Path::new("src/lib.rs") {
            return Err("a Unix backslash must stay a file-name byte".to_string());
        }
        Ok(())
    }

    #[test]
    fn seam_binding_requires_the_gap_owner_match() -> Result<(), String> {
        let entry = weakly_gripped_entry();
        repair_packet_eligibility(&entry)
            .readiness
            .canonical_gap_id
            .as_ref()
            .ok_or_else(|| "fixture seam must name a canonical gap".to_string())?;
        let output = output(std::slice::from_ref(&super::super::gaps::test_finding()?))?;
        let mut snapshot = Snapshot::from_output(&output, Some("root:sha256:a"))
            .map_err(|failure| failure.detail)?;
        // The binding names the snapshot item itself (`gap:test:1`), so the
        // read proceeds past binding selection and the fail-closed result
        // can only come from the owner discrimination: the fixture finding's
        // gap owner (`checkout`) is not the seam's owner
        // (`pricing::discounted_total`), so no committed finding names this
        // item with the bound seam's owner.
        snapshot.card_producers = Some(SnapshotCardProducers {
            config: RiprConfig::default(),
            consumed_sources: Default::default(),
            repository_head: "abc123".to_string(),
            bindings: vec![binding_for(&entry, "gap:test:1")],
            candidate_seams: vec![entry.clone()],
            completeness: crate::mcp::repair_admission::InventoryCompleteness::Complete,
        });
        let session = WorkspaceSession {
            last_good: Some(Arc::new(snapshot)),
            ..WorkspaceSession::default()
        };
        match session.repair_card_document("gap:test:1", None, None) {
            Ok(value) => Err(format!(
                "owner-mismatched binding must fail closed: {value}"
            )),
            Err(failure) if failure.code == CODE_SEAM_NOT_FOUND => Ok(()),
            Err(failure) => Err(format!("unexpected code: {}", failure.code)),
        }
    }

    #[test]
    fn item_binding_owner_discriminates_at_bind_time() -> Result<(), String> {
        let entry = weakly_gripped_entry();
        let canonical_id = repair_packet_eligibility(&entry)
            .readiness
            .canonical_gap_id
            .clone()
            .ok_or_else(|| "fixture seam must name a canonical gap".to_string())?;
        let owner = entry.seam.owner().to_string();
        // Positive: a finding that names the readiness gap with this seam's
        // owner credits the seam with the item at bind time.
        let mut finding = super::super::gaps::test_finding()?;
        let gap = finding
            .canonical_gap
            .as_mut()
            .ok_or_else(|| "fixture finding must name a canonical gap".to_string())?;
        gap.id = canonical_id.clone();
        gap.owner = owner;
        let matched_output = output(std::slice::from_ref(&finding))?;
        let snapshot = Snapshot::from_output(&matched_output, Some("root:sha256:a"))
            .map_err(|failure| failure.detail)?;
        let bound = item_bound_by_seam(&snapshot, &entry, std::slice::from_ref(&entry))
            .ok_or_else(|| "owner-matching seam must bind its item at bind time".to_string())?;
        if bound.canonical_id != canonical_id {
            return Err(format!("bound the wrong item: {}", bound.canonical_id));
        }
        // Negative: a finding that names the same gap with a different owner
        // must not credit this seam with the item — the committed finding is
        // the producer of the gap-to-owner record, so the bind fails closed.
        let mut other = super::super::gaps::test_finding()?;
        let other_gap = other
            .canonical_gap
            .as_mut()
            .ok_or_else(|| "fixture finding must name a canonical gap".to_string())?;
        other_gap.id = canonical_id;
        other_gap.owner = "checkout".to_string();
        let other_output = output(std::slice::from_ref(&other))?;
        let other_snapshot = Snapshot::from_output(&other_output, Some("root:sha256:a"))
            .map_err(|failure| failure.detail)?;
        if item_bound_by_seam(&other_snapshot, &entry, std::slice::from_ref(&entry)).is_some() {
            return Err("owner-mismatched seam must bind no item at bind time".to_string());
        }
        Ok(())
    }

    /// A live-shaped headline seam: the file and rust-index symbol-id owner a
    /// produced B4-style finding names, with no related-test evidence (the
    /// bind needs identity only, never grip).
    fn live_shaped_entry() -> ClassifiedSeam {
        live_shaped_entry_at(12)
    }

    fn live_shaped_entry_at(byte_offset: usize) -> ClassifiedSeam {
        let seam = RepoSeam::new(
            "src/lib.rs",
            "src/lib.rs::discounted_total",
            SeamKind::PredicateBoundary,
            byte_offset,
            2,
            "amount > discount_threshold",
            RequiredDiscriminator::BoundaryValue {
                description: "amount > discount_threshold".to_string(),
            },
            ExpectedSink::ReturnValue,
        );
        let seam_id = seam.id().clone();
        ClassifiedSeam {
            seam,
            evidence: TestGripEvidence {
                seam_id,
                related_tests: vec![Arc::new(RelatedTestGrip {
                    assertion_targets_non_function: None,
                    test_name: "discounted_total_boundary".to_string(),
                    file: PathBuf::from("tests/pricing.rs"),
                    line: 12,
                    test_target: Some(TestTargetEvidence::fixture(
                        "discounted_total_boundary",
                        Path::new("tests/pricing.rs"),
                        12,
                    )),
                    oracle_kind: OracleKind::ExactValue,
                    oracle_strength: OracleStrength::Strong,
                    evidence_summary: "asserts the discounted total".to_string(),
                    relation_reason: crate::domain::RelationReason::DirectOwnerCall,
                    relation_confidence: crate::domain::RelationConfidence::High,
                })],
                reach: stage(crate::domain::StageState::Yes),
                unresolved_reach_limit: None,
                activate: stage(crate::domain::StageState::Yes),
                propagate: stage(crate::domain::StageState::Yes),
                observe: stage(crate::domain::StageState::Yes),
                discriminate: stage(crate::domain::StageState::No),
                observed_values: Vec::new(),
                missing_discriminators: Vec::new(),
                statically_contradicted_related_tests: 0,
                new_test_target: None,
            },
            class: SeamGripClass::WeaklyGripped,
        }
    }

    /// #7162: a produced finding whose gap structurally names the seam binds
    /// the seam to the finding's item — the join the content-hash branch can
    /// never make. A sibling owner and an ambiguous duplicate twin both bind
    /// nothing.
    #[test]
    fn producer_shaped_finding_binds_its_item_at_bind_time() -> Result<(), String> {
        let entry = live_shaped_entry();
        let producer_id = "gap:rust:src/lib.rs:discounted_total:predicate_boundary:predicate:amount==discount_threshold";
        let seam_gap_id = repair_packet_eligibility(&entry)
            .readiness
            .canonical_gap_id
            .clone()
            .ok_or_else(|| "fixture seam must name a canonical gap".to_string())?;
        if producer_id == seam_gap_id {
            return Err("the producer id must differ from the content-hash id".to_string());
        }
        // Positive: the unique producer match binds the finding's item.
        let mut finding = super::super::gaps::test_finding()?;
        let gap = finding
            .canonical_gap
            .as_mut()
            .ok_or_else(|| "fixture finding must name a canonical gap".to_string())?;
        gap.id = producer_id.to_string();
        gap.file = "src/lib.rs".to_string();
        gap.owner = "discounted_total".to_string();
        gap.probe_kind = "predicate".to_string();
        // #7177: the probe line must fall on the seam.
        finding.probe.location.line = entry.seam.display_line();
        let matched_output = output(std::slice::from_ref(&finding))?;
        let snapshot = Snapshot::from_output(&matched_output, Some("root:sha256:a"))
            .map_err(|failure| failure.detail)?;
        let bound = item_bound_by_seam(&snapshot, &entry, std::slice::from_ref(&entry))
            .ok_or_else(|| "producer-shaped seam must bind its item at bind time".to_string())?;
        if bound.canonical_id != producer_id {
            return Err(format!("bound the wrong item: {}", bound.canonical_id));
        }
        // Negative: the same gap shape with a sibling owner binds nothing.
        let mut other = super::super::gaps::test_finding()?;
        let other_gap = other
            .canonical_gap
            .as_mut()
            .ok_or_else(|| "fixture finding must name a canonical gap".to_string())?;
        other_gap.id = producer_id.to_string();
        other_gap.file = "src/lib.rs".to_string();
        other_gap.owner = "other_total".to_string();
        other_gap.probe_kind = "predicate".to_string();
        let other_output = output(std::slice::from_ref(&other))?;
        let other_snapshot = Snapshot::from_output(&other_output, Some("root:sha256:a"))
            .map_err(|failure| failure.detail)?;
        if item_bound_by_seam(&other_snapshot, &entry, std::slice::from_ref(&entry)).is_some() {
            return Err("a sibling owner's gap must bind no item at bind time".to_string());
        }
        // Negative: twin findings sharing the shape are ambiguous and bind
        // nothing rather than crediting the seam with a sibling's item.
        let mut twin = finding.clone();
        twin.id = "finding:test:2".to_string();
        let twin_output = output(&[finding, twin])?;
        let twin_snapshot = Snapshot::from_output(&twin_output, Some("root:sha256:a"))
            .map_err(|failure| failure.detail)?;
        if item_bound_by_seam(&twin_snapshot, &entry, std::slice::from_ref(&entry)).is_some() {
            return Err("ambiguous producer twins must bind no item at bind time".to_string());
        }
        Ok(())
    }

    /// #7162: binding is not projection — an exposed finding (which the
    /// witness authority deliberately refuses to relabel as a gap) still binds
    /// its seam to its item; the card simply carries no witness, exactly like
    /// the CLI card for the same seam.
    #[test]
    fn exposed_finding_binds_its_item_without_projecting_a_witness() -> Result<(), String> {
        let entry = live_shaped_entry();
        let producer_id = "gap:rust:src/lib.rs:discounted_total:predicate_boundary:predicate:amount==discount_threshold";
        let mut finding = super::super::gaps::test_finding()?;
        finding.class = ExposureClass::Exposed;
        finding.activation.missing_discriminators.clear();
        let gap = finding
            .canonical_gap
            .as_mut()
            .ok_or_else(|| "fixture finding must name a canonical gap".to_string())?;
        gap.id = producer_id.to_string();
        gap.file = "src/lib.rs".to_string();
        gap.owner = "discounted_total".to_string();
        gap.probe_kind = "predicate".to_string();
        // #7177: the probe line must fall on the seam.
        finding.probe.location.line = entry.seam.display_line();
        let matched_output = output(std::slice::from_ref(&finding))?;
        let snapshot = Snapshot::from_output(&matched_output, Some("root:sha256:a"))
            .map_err(|failure| failure.detail)?;
        let bound = item_bound_by_seam(&snapshot, &entry, std::slice::from_ref(&entry))
            .ok_or_else(|| "an exposed finding must still bind its item".to_string())?;
        if bound.canonical_id != producer_id {
            return Err(format!("bound the wrong item: {}", bound.canonical_id));
        }
        let readiness = repair_packet_eligibility(&entry).readiness;
        if witness_from_findings(
            &snapshot.findings,
            &entry,
            readiness.canonical_gap_id.as_deref(),
            std::slice::from_ref(&entry),
        )
        .is_some()
        {
            return Err("an exposed finding must project no witness".to_string());
        }
        Ok(())
    }

    /// #7179: nested-span collision — two headline predicate boundaries in one
    /// function (same file/owner/kind) where an outer span strictly encloses an
    /// inner span (e.g. `(a > 10) == flag` lines 2..4 vs `a > 10` line 2..2).
    /// One producer finding at the inner comparison's line binds the inner seam
    /// only and never the outer seam, preserving the inner binding in MCP.
    #[test]
    fn nested_seam_binds_inner_and_refuses_outer_at_bind_time() -> Result<(), String> {
        let outer_span = crate::analysis::seams::SeamSpan {
            start_line: 2,
            start_column: 1,
            end_line: 4,
            end_column: 10,
        };
        let inner_span = crate::analysis::seams::SeamSpan {
            start_line: 2,
            start_column: 5,
            end_line: 2,
            end_column: 11,
        };
        let mut outer = live_shaped_entry_at(12);
        outer.seam = outer.seam.with_span(outer_span);
        let mut inner = live_shaped_entry_at(16);
        inner.seam = inner.seam.with_span(inner_span);
        let candidates = [outer.clone(), inner.clone()];

        let producer_id = "gap:rust:src/lib.rs:discounted_total:predicate_boundary:predicate:amount==discount_threshold";
        let mut finding = super::super::gaps::test_finding()?;
        let gap = finding
            .canonical_gap
            .as_mut()
            .ok_or_else(|| "fixture finding must name a canonical gap".to_string())?;
        gap.id = producer_id.to_string();
        gap.file = "src/lib.rs".to_string();
        gap.owner = "discounted_total".to_string();
        gap.probe_kind = "predicate".to_string();
        finding.probe.location.line = 2;

        let matched_output = output(std::slice::from_ref(&finding))?;
        let snapshot = Snapshot::from_output(&matched_output, Some("root:sha256:a"))
            .map_err(|failure| failure.detail)?;

        let inner_bound = item_bound_by_seam(&snapshot, &inner, &candidates);
        if inner_bound.is_none() {
            return Err("the inner seam must bind the finding on its span".to_string());
        }

        let outer_bound = item_bound_by_seam(&snapshot, &outer, &candidates);
        if outer_bound.is_some() {
            return Err("the outer seam must not bind the inner finding's item".to_string());
        }

        // When candidates are recorded, inner resolves the card document while
        // outer fails closed with seam_not_found.
        let mut session_snapshot = snapshot;
        session_snapshot.card_producers = Some(SnapshotCardProducers {
            config: RiprConfig::default(),
            consumed_sources: Default::default(),
            repository_head: "abc123".to_string(),
            bindings: vec![binding_for(&inner, producer_id)],
            candidate_seams: candidates.to_vec(),
            completeness: crate::mcp::repair_admission::InventoryCompleteness::Complete,
        });
        let session = WorkspaceSession {
            last_good: Some(Arc::new(session_snapshot)),
            ..WorkspaceSession::default()
        };
        let root = temp_root()?;
        std::fs::create_dir_all(&root).map_err(|error| format!("create temp root: {error}"))?;
        let read = session.repair_card_document(producer_id, None, Some(&root));
        std::fs::remove_dir_all(&root).map_err(|error| format!("clean temp root: {error}"))?;
        let card_doc =
            read.map_err(|fail| format!("inner repair card document failed: {}", fail.detail))?;
        if card_doc.is_null() {
            return Err("inner repair card document must not be null".to_string());
        }

        // Negative: if outer were somehow bound, re-verification at read time refuses outer.
        let mut outer_session_snapshot =
            Snapshot::from_output(&matched_output, Some("root:sha256:a"))
                .map_err(|failure| failure.detail)?;
        outer_session_snapshot.card_producers = Some(SnapshotCardProducers {
            config: RiprConfig::default(),
            consumed_sources: Default::default(),
            repository_head: "abc123".to_string(),
            bindings: vec![binding_for(&outer, producer_id)],
            candidate_seams: candidates.to_vec(),
            completeness: crate::mcp::repair_admission::InventoryCompleteness::Complete,
        });
        let outer_session = WorkspaceSession {
            last_good: Some(Arc::new(outer_session_snapshot)),
            ..WorkspaceSession::default()
        };
        let root = temp_root()?;
        std::fs::create_dir_all(&root).map_err(|error| format!("create temp root: {error}"))?;
        let outer_read = outer_session.repair_card_document(producer_id, None, Some(&root));
        std::fs::remove_dir_all(&root).map_err(|error| format!("clean temp root: {error}"))?;
        match outer_read {
            Err(failure) if failure.code == CODE_SEAM_NOT_FOUND => {}
            other => {
                return Err(format!(
                    "outer seam must fail with seam_not_found, got: {other:?}"
                ));
            }
        }

        Ok(())
    }

    /// #7162: an item claimed by two sibling seams binds neither — the
    /// ambiguity is refused at commit time instead of letting the read bind
    /// the first claimant.
    #[test]
    fn retain_unambiguous_item_bindings_drops_shared_items() -> Result<(), String> {
        let entry = weakly_gripped_entry();
        let mut bindings = vec![
            binding_for(&entry, "gap:shared"),
            binding_for(&entry, "gap:shared"),
            binding_for(&entry, "gap:single"),
        ];
        retain_unambiguous_item_bindings(&mut bindings);
        if bindings.len() != 1 {
            return Err(format!(
                "shared claims must drop, leaving one binding: {}",
                bindings.len()
            ));
        }
        if bindings[0].item_canonical_id != "gap:single" {
            return Err("the singleton claim must survive".to_string());
        }
        Ok(())
    }
}
