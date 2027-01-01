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
    card_test_goal, finding_for_seam, latest_attempt_for_seam, witness_from_findings,
    workspace_identity_for,
};
use crate::app::task_first::{
    RepairSubjectOutcome, resolve_repair_subject_in, unknown_repair_item_is_terminal,
    unknown_repair_item_reason,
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
    /// The item's finding id: unique where a canonical id can be shared by
    /// several items, each bound to its own seam (#20431).
    pub(crate) item_finding_id: String,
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

/// Seam inventory refusal when a corpus file changed between hashing and the
/// inventory read (#21862). Classified on the unbounded authority message
/// before `AttemptFailure` bounds `detail`.
pub(crate) const SEAM_INVENTORY_CHANGED_DURING_ANALYSIS: &str = "changed during analysis";

const INVENTORY_SOURCE_MOVED_DATA_KEY: &str = "inventory_source_moved";

/// Typed `analysis_failed` for the seam inventory authority. The source-move
/// flag is derived from the full error text, not the bounded `detail`.
pub(crate) fn inventory_authority_attempt_failure(error: &str) -> AttemptFailure {
    let source_moved = error.contains(SEAM_INVENTORY_CHANGED_DURING_ANALYSIS);
    let mut failure = AttemptFailure::new(
        CODE_ANALYSIS_FAILED,
        format!("the seam inventory authority failed during refresh: {error}"),
        "retry with ripr_refresh; if the failure persists, run `ripr agent packet` in the repository",
    );
    if source_moved {
        failure = failure.with_data(json!({ INVENTORY_SOURCE_MOVED_DATA_KEY: true }));
    }
    failure
}

/// Whether a gathered inventory failure means the saved source moved mid-refresh.
pub(crate) fn inventory_gather_failure_source_moved(failure: &AttemptFailure) -> bool {
    failure.code == CODE_ANALYSIS_FAILED
        && (failure.data.get(INVENTORY_SOURCE_MOVED_DATA_KEY) == Some(&json!(true))
            || failure
                .detail
                .contains(SEAM_INVENTORY_CHANGED_DURING_ANALYSIS))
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
        .map_err(|error| inventory_authority_attempt_failure(&error))?;
        completeness = match scoped.repo_seam_limit {
            Some(limit) => {
                // The scoped walk already lifts a default-cap cut within the
                // repair ceiling when every Rust file was admitted
                // (`repair_widens_cut`), so a cut that reaches here is the
                // operator's explicit limit, past the ceiling, has declined
                // Rust files, or comes from a scoped result stored before the
                // walk lifted it. The last two still take one rerun at the
                // exact total, judged the way `ripr repair` judges it (#1887);
                // with declined files that rerun keeps the cut too.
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
    verify_consumed_paths(
        root,
        snapshot,
        item,
        &producers.consumed_sources,
        &evidence_paths,
        surface,
    )
}

/// A worktree snapshot whose saved source or `HEAD` changed while the refresh
/// ran describes no single saved state, so the card and repair preparation
/// refuse with the same typed `stale_snapshot` the request-time drift check
/// uses, and route to a refresh, which settles it (#17764). A withheld
/// custody with any other cause keeps its own refusal.
pub(super) fn refuse_source_moved_during_refresh(
    snapshot: &Snapshot,
    item: &GapItem,
    surface: &str,
) -> Result<(), AttemptFailure> {
    let Some(reason) = snapshot.source_moved_during_refresh() else {
        return Ok(());
    };
    Err(AttemptFailure::new(
        CODE_STALE_SNAPSHOT,
        format!(
            "{surface} for canonical item {} is unavailable: the saved source changed while ripr_refresh ran ({reason}), so the snapshot describes no single saved state",
            item.canonical_id
        ),
        "run ripr_refresh again once the edits are saved, then retry",
    )
    .with_data(json!({ "current_snapshot_id": snapshot.snapshot_id })))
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
    consumed: &crate::analysis::consumed_source::ConsumedRustSources,
    paths: &[PathBuf],
    surface: &str,
) -> Result<(), AttemptFailure> {
    if let Some(drift) = consumed.first_drift(paths.iter().map(PathBuf::as_path), |relative| {
        // A checkout can hold a FIFO or a device at a source path, so the
        // custody re-read takes the repository-file reader: it reads a
        // regular file only and refuses anything else instead of blocking the
        // adapter on `open` forever (#19222).
        crate::bounded_input::read_repository_file_bytes(root.join(relative)).ok()
    }) {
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
                item_finding_id: item.finding_id.clone(),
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

/// The test goal of a ready item's bound seam, as `ripr_get_repair_card`
/// projects it (`card.exact_blocker`, `card.assertion_goal_detail`), read
/// from the snapshot's retained producers without filesystem access. The
/// binding is re-verified with the shared bind rule, as the card read does;
/// an unbound or stale binding yields nulls, never another seam's goal.
pub(super) fn prepared_test_goal(snapshot: &Snapshot, item: &GapItem) -> Value {
    let producers = snapshot.card_producers.as_ref();
    let goal = producers
        .filter(|_| !names_several_seams(item))
        .and_then(|producers| {
            let binding = producers
                .bindings
                .iter()
                .find(|binding| binding.item_finding_id == item.finding_id)?;
            let entry = &binding.seam;
            let rebound = item_bound_by_seam(snapshot, entry, &producers.candidate_seams)?;
            if rebound.finding_id != item.finding_id {
                return None;
            }
            let readiness = repair_packet_eligibility(entry).readiness;
            let witness = witness_from_findings(
                &snapshot.findings,
                entry,
                readiness.canonical_gap_id.as_deref(),
                &producers.candidate_seams,
            )
            .map(|(_, witness)| witness);
            Some(card_test_goal(entry, witness.as_ref()))
        });
    json!({
        "missing_discriminator": goal.as_ref().and_then(|goal| goal.missing_discriminator.clone()),
        "suggested_assertion": goal.and_then(|goal| goal.suggested_assertion),
    })
}

/// Whether the shared gate resolves this item to several seams (#20431), as
/// the list row and `ripr_prepare_repair` report it.
fn names_several_seams(item: &GapItem) -> bool {
    item.repair_readiness.ineligibility == Some(super::repair_admission::SEAM_AMBIGUOUS)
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
            .entry(binding.item_finding_id.clone())
            .or_insert(0_usize) += 1;
    }
    bindings.retain(|binding| {
        claims
            .get(&binding.item_finding_id)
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
    // A seam the agent policy omits refuses as `policy_omitted`, in the
    // CLI's words, whether or not the gate admits it.
    let omitted_failure = |seam_id: &str| {
        producers
            .candidate_seams
            .iter()
            .find(|entry| entry.seam.id().as_str() == seam_id)
            .and_then(|entry| {
                policy.omission_reason_for_class(entry.class, Some(entry.seam.file()))
            })
            .map(|reason| policy_omitted_failure(seam_id, &reason, item.is_closed_gap()))
    };
    match resolve_repair_subject_in(
        &producers.candidate_seams,
        policy,
        &item.finding_id,
        crate::app::task_first::RefusalRoot::implicit(None),
    ) {
        RepairSubjectOutcome::Seam(seam_id) => omitted_failure(&seam_id).unwrap_or_else(unbound),
        RepairSubjectOutcome::Ineligible {
            seam_id,
            reason,
            kind,
        } => {
            if let Some(failure) = omitted_failure(&seam_id) {
                return failure;
            }
            // An already-gripped seam the policy still lists is a closed gap,
            // not a test to write (`seam_already_gripped` on the list).
            // Closed only when the ITEM's own finding is `exposed` (the same
            // typed check `policy_omitted_failure` uses): a weaker finding on
            // a gripped seam is still open and keeps the gate wording below.
            if matches!(kind, crate::app::task_first::RefusalKind::AlreadyGripped)
                && item.is_closed_gap()
            {
                return AttemptFailure::new(
                    AgentCardRefusalKind::SeamNotFound.as_str(),
                    format!(
                        "agent card: canonical item {} resolves to seam `{seam_id}`, which existing tests already check, so there is no repair card to read and nothing to repair: {reason}",
                        item.canonical_id
                    ),
                    "none: the gap is closed; ripr_refresh only after further edits",
                );
            }
            // The shared gate names one seam and refuses it. Say so in the
            // gate's own words, as `ripr agent card` and ripr_prepare_repair
            // do for the same item, instead of a bare "no seam binds" that
            // contradicts the list's `seam_gate_refused` row (#18039).
            AttemptFailure::new(
                AgentCardRefusalKind::SeamNotFound.as_str(),
                format!(
                    "agent card: canonical item {} resolves to seam `{seam_id}`, which is not repair-eligible, so there is no repair card to read: {reason}",
                    item.canonical_id
                ),
                GATE_REFUSED_CARD_RECOVERY,
            )
        }
        // #16996: the item came from the current snapshot (`require_item`
        // resolved it before binding), so its id is never stale here: an id
        // the snapshot does not hold refuses earlier with `item_not_found`
        // and keeps the re-list route. The CLI reason calls a Rust probe id
        // "stale", which fits a pasted `ripr check` id but not a listed one,
        // and its re-list-then-retry recovery would return the same id and
        // loop an agent. A non-Rust or `static_unknown` item keeps the CLI's
        // own terminal cause (#10718); every in-snapshot item routes to the
        // manual route `ripr_prepare_repair` gives (`write_test_by_hand`).
        RepairSubjectOutcome::Unknown => {
            let cause = if unknown_repair_item_is_terminal(&item.finding_id) {
                unknown_repair_item_reason(None, &item.finding_id)
            } else {
                format!(
                    "finding id `{}` is in the current snapshot, so the id is current and re-listing returns it unchanged, but the snapshot's seam inventory resolves it to no repair seam (for example a compound condition the inventory records only as narrower sub-expressions)",
                    item.finding_id
                )
            };
            AttemptFailure::new(
                AgentCardRefusalKind::SeamNotFound.as_str(),
                format!(
                    "agent card cannot name a seam for canonical item {}: {cause}",
                    item.canonical_id
                ),
                IN_SNAPSHOT_SEAM_NOT_FOUND_RECOVERY,
            )
        }
        // Several seams name the item and the card never picks one; the
        // canonical-id card read cannot choose a seam either, so name the
        // candidates as `ripr agent card` does and route to the manual
        // route (#18039).
        RepairSubjectOutcome::Ambiguous {
            seam_ids,
            descriptions,
        } => {
            const MAX_LISTED: usize = 8;
            // Each description already leads with its seam id.
            let mut listed: Vec<String> = descriptions.clone();
            listed.sort_unstable();
            listed.truncate(MAX_LISTED);
            if seam_ids.len() > MAX_LISTED {
                listed.push(format!("and {} more", seam_ids.len() - MAX_LISTED));
            }
            AttemptFailure::new(
                AgentCardRefusalKind::SeamNotFound.as_str(),
                format!(
                    "agent card: canonical item {} names {} seams and the card never picks one, so there is no repair card to read: {}",
                    item.canonical_id,
                    seam_ids.len(),
                    listed.join(", ")
                ),
                AMBIGUOUS_CARD_RECOVERY,
            )
        }
    }
}

/// The recovery for a card read of an item the shared repair gate names one
/// seam for and refuses (#18039): the same manual route `ripr_prepare_repair`
/// gives the item (`write_test_by_hand`).
const GATE_REFUSED_CARD_RECOVERY: &str = "read the item's evidence with ripr_get_gap (its `missing` and `recommended_next_step`), add or tighten the test by hand, and confirm it fails when you break the changed line; no second ripr_refresh is needed; the shared repair gate refuses this seam, so calling ripr_get_repair_card or ripr_prepare_repair again changes nothing";

/// The recovery for an item whose repair start waits only on an uncommitted
/// inline test target (#21275). An agent usually has uncommitted edits, so the
/// manual route comes first: it needs no commit.
const HELD_TARGET_CARD_RECOVERY: &str = "read the item's evidence with ripr_get_gap (its `missing` and `recommended_next_step`), add or tighten the test by hand, and confirm it fails when you break the changed line; no second ripr_refresh is needed; for the guided repair instead, commit or stash the file named above, run ripr_refresh, and read the card then";

/// The recovery for a card read of an item several seams name (#18039).
const AMBIGUOUS_CARD_RECOVERY: &str = "read the item's evidence with ripr_get_gap (its `missing` and `recommended_next_step`), add or tighten the test by hand, and confirm it fails when you break the changed line; no second ripr_refresh is needed; for one candidate's card, the CLI's agent card command takes --seam-id with a seam named above. Calling ripr_get_repair_card again with this id changes nothing";

/// The recovery for a `seam_not_found` card refusal of an item the current
/// snapshot holds but no seam resolves (#16996): the manual route
/// `ripr_prepare_repair`'s `write_test_by_hand` names for the same item. It
/// states that repeating the call changes nothing, so the derived remedy
/// never reports a retry.
const IN_SNAPSHOT_SEAM_NOT_FOUND_RECOVERY: &str = "read the item's evidence with ripr_get_gap (its `missing` and `recommended_next_step`), add or tighten the test by hand, and confirm it fails when you break the changed line; no second ripr_refresh is needed; this item has no seam to bind a repair card, so re-listing ids or calling ripr_get_repair_card again changes nothing";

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
        let item = snapshot.require_single_item(canonical_id)?;
        refuse_source_moved_during_refresh(snapshot, item, "repair card")?;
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
                super::workspace::SourceCustody::NotEstablished { reason, .. } => reason.as_str(),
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
        // #20431: the binding joins one seam to one finding by line, while
        // the shared gate can resolve that finding to several seams. The
        // list's verdict wins: an ambiguous item binds no card.
        if names_several_seams(item) {
            return Err(unbound_item_refusal(item, producers));
        }
        let Some(binding) = producers
            .bindings
            .iter()
            .find(|binding| binding.item_finding_id == item.finding_id)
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
        if rebound.is_none_or(|bound| bound.finding_id != item.finding_id) {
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
            return Err(AttemptFailure::new(
                AgentCardRefusalKind::IncompleteInventory.as_str(),
                format!(
                    "repair card for canonical item {} was refused: {}. A card needs `{file}` committed or stashed first; a test written by hand does not",
                    item.canonical_id,
                    item.repair_readiness
                        .seam_detail
                        .as_deref()
                        .unwrap_or("the shared repair gate refuses this seam")
                ),
                HELD_TARGET_CARD_RECOVERY,
            ));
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
            // #16981: the routes replay the snapshot's explicit base; a
            // default-base snapshot keeps the short routes.
            analysis_base: snapshot.base.as_deref(),
        })
        .map_err(agent_card_failure)?;
        let card_value = serde_json::to_value(&card).map_err(|error| {
            AttemptFailure::new(
                CODE_ANALYSIS_FAILED,
                format!("serialize the repair card: {error}"),
                "retry with ripr_refresh",
            )
        })?;
        // #20431: members of a shared id bind their own seams, so no member
        // the list and prepare refuse may read a ready card.
        if item.is_id_shared() && !item.repair_readiness.ready && !card_is_not_ready(&card_value) {
            return Err(AttemptFailure::new(
                CODE_SEAM_NOT_FOUND,
                format!(
                    "repair card for finding {} was refused: the item's list row is not repair-ready ({})",
                    item.finding_id,
                    item.repair_readiness
                        .ineligibility
                        .unwrap_or("repair_not_established")
                ),
                GATE_REFUSED_CARD_RECOVERY,
            ));
        }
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
        let item_address = item.address().to_string();
        let mcp_detail_routes = mcp_detail_routes(&card_value, &item_address);
        let finding_guidance =
            card_is_not_ready(&card_value).then(|| super::gaps::finding_guidance(item));
        // A ready card's own next action is a CLI command, and every
        // `mcp_detail_routes` entry is an evidence read. The MCP step that
        // starts the repair is ripr_prepare_repair on this item: name it, only
        // when readiness is explicitly true (fail-closed, like the guidance).
        let repair_route = (!card_is_not_ready(&card_value)).then(|| {
            json!({
                "tool": "ripr_prepare_repair",
                "arguments": { "canonical_id": item_address },
            })
        });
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
                "basis": CURRENTNESS_BASIS,
            },
            "claim_boundary": "One bounded repair card for one canonical item of one committed snapshot, assembled by the same shared application authority as the CLI and standard-LSP handoffs. This projection edits nothing, executes nothing, and never upgrades readiness, actionability, or currentness.",
            "limitations": [CARD_LIMITATIONS],
            "links": {
                "snapshot": format!("ripr://snapshot/{snapshot_id}"),
                "gap": format!("ripr://gap/{item_address}"),
                "repair_attempt": durable_attempt,
                "receipt": receipt,
            },
        });
        if let Some(guidance) = finding_guidance {
            document["finding_guidance"] = guidance;
        }
        if let Some(route) = repair_route {
            document["repair_route"] = route;
        }
        if !mcp_detail_routes.is_empty() {
            document["mcp_detail_routes"] = Value::Array(mcp_detail_routes);
        }
        super::workspace::mark_stale_after_failure(&mut document, self);
        bounded_document(document, RECOVERY_REPAIR_TOO_LARGE)
    }
}

/// What binds the card's currentness (#17485). The analyzed head and the
/// evidence-scope dirty-state probe are commit-time facts, but every read
/// re-verifies the captured digests of the card's evidence files and refuses
/// with `stale_snapshot` when one changed ([`verify_consumed_source_custody`]),
/// so the basis must not say that such an edit rides the card unseen.
pub(super) const CURRENTNESS_BASIS: &str = "analyzed head and dirty-state probe bound at ripr_refresh; each read re-checks the card's evidence files and refuses with stale_snapshot if one changed; a HEAD move or other edit needs ripr_refresh";

/// One per-card limitation (#17485). The cross-transport comparison rules
/// (analyzed head, portable `.` display root, durable-only attempts, equal
/// config identity) are the same on every card and live in
/// docs/interop/mcp.md; repeating four sentences on each card cost ~800
/// bytes of an agent's repair read. The entry is kept, not emptied, so the
/// array never reads as "no limitations".
pub(super) const CARD_LIMITATIONS: &str = "compare cards across transports only at the same analyzed head and config identity; the next-action display (root `.`) is presentation, never execution authority; session transactions never ride a card";

/// Fail-closed: only an explicit `repair_ready: true` suppresses guidance.
fn card_is_not_ready(card: &Value) -> bool {
    card.pointer("/readiness/repair_ready")
        .and_then(Value::as_bool)
        != Some(true)
}

/// The CLI routes a card names whose finding-level detail `ripr_get_gap`
/// carries (evidence, related tests, `missing`, `recommended_next_step`).
/// `ripr_get_gap` is not the unbounded agent packet; the CLI route strings are
/// preserved unchanged for that.
///
/// One entry names the tool and the id once and lists the routes (#17485):
/// every route maps to the same `ripr_get_gap` call, so repeating the tool
/// and the full canonical id beside each route told a reader nothing more.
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
    let cli_routes: Vec<&str> = cli_routes
        .into_iter()
        .filter(|route| {
            route.starts_with("ripr agent packet")
                || route.starts_with("ripr explain")
                || route.starts_with("ripr check")
        })
        .filter(|route| seen.insert(*route))
        .collect();
    if cli_routes.is_empty() {
        return Vec::new();
    }
    vec![json!({
        "mcp_tool": "ripr_get_gap",
        "canonical_id": canonical_id,
        "cli_routes": cli_routes,
    })]
}

#[cfg(test)]
mod tests;
