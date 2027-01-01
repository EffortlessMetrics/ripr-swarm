//! Seam-level repair admission for MCP repair readiness (#8717).
//!
//! The repair gate the CLI applies to an explicit repair item
//! (`ripr repair <finding-id>`, `ripr agent repair --seam-id <item>`) is a
//! seam-level decision: [`resolve_repair_subject_in`] names the one seam an
//! item resolves to and applies the shared repair-admission gate
//! (headline-eligible class, resolved cross-language visibility, a ready
//! repair route, brief policy). Finding-level producer facts alone cannot
//! make that decision: the producer may classify a finding as weak while the
//! seam's own tests already check it, and an item can be "ready" over
//! finding facts while the CLI refuses the very same item.
//!
//! This module runs the shared resolver once per committed finding while the
//! refresh attempt holds its diff-scoped seam inventory, and hands the
//! verdicts to the snapshot projection. The projection treats the verdict as
//! a conjunct of repair readiness: a finding is repair-ready only when its
//! finding-level facts hold *and* the shared validator admits its seam. The
//! MCP adapter keeps no parallel validator and never reads a refusal as
//! readiness: an item the inventory does not resolve, resolves ambiguously,
//! or refuses is not ready, and says why with the CLI's own reason.

use crate::analysis::ClassifiedSeam;
use crate::app::agent_brief::AgentBriefPolicy;
use crate::app::task_first::{
    RefusalKind, RefusalRoot, RepairSubjectOutcome, resolve_repair_subject_in,
};
use crate::domain::{ExposureClass, Finding};
use std::collections::HashMap;

/// Typed reason: the shared gate names the seam and its existing tests
/// already check it (`exposed`), so no static gap remains to repair.
pub(crate) const SEAM_ALREADY_GRIPPED: &str = "seam_already_gripped";
/// Typed reason: the shared gate names the seam and refuses it for another
/// reason (route not ready, cross-language limits, policy omission, ...).
pub(crate) const SEAM_GATE_REFUSED: &str = "seam_gate_refused";
/// Typed reason: several seams name the finding; the resolver never picks.
pub(crate) const SEAM_AMBIGUOUS: &str = "seam_ambiguous";
/// Typed reason: no classified seam names the finding.
pub(crate) const SEAM_NOT_FOUND: &str = "seam_not_found";

/// Typed reason: the seam inventory of the change (the seams that could
/// bind a changed item, #23758) is truncated by the seam limit, or its
/// completeness could not be established. No item may be repair-ready in
/// that state (#9108). The CLI judges its own scope (the changed files for a
/// bare start, the item's file for a named item), so the two can differ.
pub(crate) const SEAM_INVENTORY_TRUNCATED: &str = "seam_inventory_truncated";

/// What an MCP client can do about a truncated change (#23758). The cap is an
/// environment variable of the server process, which no tool argument sets,
/// so the first step is the one the client controls.
pub(crate) const NARROW_THE_REFRESH: &str = "retry ripr_refresh with a nearer `base` so the change holds fewer seams; the cap is RIPR_REPO_EXPOSURE_SEAM_LIMIT in the environment the MCP server was started with (a larger count, or 0 to remove it)";
/// #7357: a saved tracked-worktree snapshot carries no consumed-source
/// commitment spanning its findings and the live seam inventory, so repair
/// readiness is refused rather than claimed current.
pub(crate) const SEAM_WORKTREE_SOURCE: &str = "worktree_source_not_committed";

/// Whether the change's seam inventory, which the MCP admission resolves
/// over, is complete. The diff-scoped inventory carries the seam-limit fact
/// judged on its own seams (#23758).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) enum InventoryCompleteness {
    /// Not truncated: admission proceeds to resolve the item.
    #[default]
    Complete,
    /// The seam limit truncated the inventory (`analyzed < total`).
    Truncated { analyzed: usize, total: usize },
    /// The limit fact could not be established (an invalid limit, or no
    /// fact); admission fails closed.
    Unverified(String),
}

impl InventoryCompleteness {
    /// Interpret the scoped inventory's limit fact exactly as
    /// `resolve_repair_subject_outcome` does: an error or a `limit_info`
    /// with `analyzed < total` is a refusal condition.
    pub(crate) fn from_inventory_limit(
        result: Result<Option<crate::analysis::SeamLimitInfo>, String>,
    ) -> Self {
        match result {
            Err(error) => Self::Unverified(error),
            Ok(Some(info)) if info.is_truncated() => Self::Truncated {
                analyzed: info.analyzed,
                total: info.total,
            },
            Ok(_) => Self::Complete,
        }
    }

    /// #13340: a diff-scoped inventory whose evidence pass failed closed
    /// carries opaque stand-in evidence for every seam, so completeness is not
    /// established. Empty limitations leave the completeness untouched.
    pub(crate) fn with_evidence_limitations(
        self,
        limitations: &[crate::analysis_outcome::AnalysisLimitation],
    ) -> Self {
        if limitations.is_empty() {
            return self;
        }
        let detail = limitations
            .iter()
            .filter_map(|limitation| limitation.bounded_detail.as_deref())
            .collect::<Vec<_>>()
            .join("; ");
        Self::Unverified(format!(
            "the seam evidence pass failed during refresh and its seams carry no exposure claim{}",
            if detail.is_empty() {
                String::new()
            } else {
                format!(": {detail}")
            }
        ))
    }

    pub(crate) fn refusal_detail(&self) -> Option<String> {
        match self {
            Self::Complete => None,
            Self::Truncated { analyzed, total } => Some(format!(
                "the shared repair gate (`ripr repair`) refuses every item while the change's seam inventory is truncated ({analyzed} of {total} seams that could bind a changed item); {NARROW_THE_REFRESH}"
            )),
            Self::Unverified(error) => Some(format!(
                "the shared repair gate (`ripr repair`) needs the complete seam inventory of the change and it could not be established: {error}; next step: if that names RIPR_REPO_EXPOSURE_SEAM_LIMIT, restart the MCP server with a valid value in its environment (no tool argument sets it), otherwise run ripr_refresh again"
            )),
        }
    }
}

/// The shared validator's verdict for one committed finding.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum SeamVerdict {
    /// Exactly one seam, admitted by the shared repair gate.
    Admitted,
    /// Exactly one seam, admitted by the shared repair gate, whose edit
    /// target is its own production file's one governed inline `#[cfg(test)]`
    /// module (#5210, #5516). The edit cage confines the repair to that
    /// module; this carries the same module the CLI before phase captures.
    AdmittedInline { file: String, module: String },
    /// Exactly one seam, admitted by the shared repair gate, whose edit target
    /// is the existing related test in `file` (`recommended_test_for`, the
    /// "test to extend" `ripr repair` names). The fix site must be that file.
    AdmittedExisting { file: String },
    /// Exactly one seam, admitted by the shared repair gate, whose only repair
    /// target is the producer-owned new-test proposal (#13204). It carries the
    /// shared projection so MCP names the same kind and file the card and
    /// packet do; the admit-or-refuse decision is the one `Admitted` made.
    AdmittedProposed(crate::analysis::new_test_target::SelectedProposal),
    /// The finding is not startable; `code` is the typed reason and
    /// `detail` the shared validator's own explanation.
    Refused { code: &'static str, detail: String },
    /// The shared repair gate names exactly one seam and holds its start only
    /// because that seam's inline test target `file` has uncommitted changes.
    /// It is a `seam_gate_refused` refusal that also carries the typed file,
    /// so no consumer parses the prose for it.
    Held { file: String, detail: String },
}

/// Per-finding verdicts from the shared validator over one refresh's seam
/// inventory.
#[derive(Clone, Debug, Default)]
pub(crate) struct SeamAdmission {
    evaluated: bool,
    by_finding: HashMap<String, SeamVerdict>,
}

impl SeamAdmission {
    /// No seam evaluation ran: verdict lookups yield `None` and the
    /// projection keeps finding-level readiness only. Production refresh
    /// never uses this; it exists for projections built directly over
    /// fabricated findings in unit tests.
    #[cfg(test)]
    pub(crate) fn unevaluated() -> Self {
        Self::default()
    }

    /// Refuse every finding with one typed reason without consulting any
    /// seam inventory (#7357): a saved tracked-worktree snapshot whose source
    /// custody was not established cannot trust its inventory, so no verdict
    /// is derived from it.
    pub(crate) fn withheld(findings: &[Finding], code: &'static str, detail: &str) -> Self {
        let by_finding = findings
            .iter()
            .map(|finding| {
                (
                    finding.id.clone(),
                    SeamVerdict::Refused {
                        code,
                        detail: detail.to_string(),
                    },
                )
            })
            .collect();
        Self {
            evaluated: true,
            by_finding,
        }
    }

    /// Run the shared repair-subject resolver for every finding over the
    /// refresh's classified seam inventory.
    pub(crate) fn evaluate(
        findings: &[Finding],
        candidate_seams: &[ClassifiedSeam],
        policy: AgentBriefPolicy<'_>,
        completeness: &InventoryCompleteness,
        root: &std::path::Path,
    ) -> Self {
        // The CLI checks inventory truncation before it resolves any item, so
        // a truncated or unverifiable inventory refuses every finding first.
        let truncation = completeness.refusal_detail();
        // The held-file probe runs git; ask it once per seam per refresh.
        let mut held_by_seam: HashMap<String, Option<String>> = HashMap::new();
        let by_finding = findings
            .iter()
            .map(|finding| {
                let verdict = match &truncation {
                    Some(detail) => SeamVerdict::Refused {
                        code: SEAM_INVENTORY_TRUNCATED,
                        detail: detail.clone(),
                    },
                    None => {
                        // The server's verdicts are consumed relative to its
                        // own workspace root, so no `--root` is worded into an
                        // emitted next command here; the sources are still
                        // read under it, so a refusal never offers a stub
                        // command that would itself refuse.
                        let mut outcome = resolve_repair_subject_in(
                            candidate_seams,
                            policy,
                            &finding.id,
                            RefusalRoot::implicit(Some(root)),
                        );
                        // #20497: one match off the finding's own changed line
                        // is an identical line the diff did not touch, so the
                        // id does not name it. Several matches stay ambiguous:
                        // the list and the card name every candidate (#18039).
                        if !matches!(outcome, RepairSubjectOutcome::Ambiguous { .. }) {
                            // A refresh names the finding's file under the root
                            // it read, a seam names it relative to that root.
                            let finding_file = crate::analysis::finding_location_text_bare(
                                root,
                                &finding.probe.location.file,
                            );
                            outcome = crate::app::task_first::narrow_probe_id_to_change(
                                outcome,
                                &finding.id,
                                candidate_seams,
                                policy,
                                RefusalRoot::implicit(Some(root)),
                                |entry| {
                                    crate::app::task_first::seam_holds_line(
                                        entry,
                                        std::path::Path::new(&finding_file),
                                        finding.probe.location.line,
                                    )
                                },
                            );
                        }
                        // A `probe:` finding id re-mints from the seam's own
                        // expression, which a changed line the seam parses
                        // differently (an `Err(..)` return, a `let _ =`
                        // predicate) never matches. The readable producer gap
                        // id is the identity the card join and `ripr repair`
                        // accept for the same item, so an unresolved finding
                        // id retries once under it; the same resolver still
                        // refuses an ambiguous or ineligible match.
                        if matches!(outcome, RepairSubjectOutcome::Unknown)
                            && let Some(gap) = &finding.canonical_gap
                        {
                            let retried = resolve_repair_subject_in(
                                candidate_seams,
                                policy,
                                &gap.id,
                                RefusalRoot::implicit(Some(root)),
                            );
                            // The gap id can name another finding's seam (a
                            // compound predicate's id names its inner
                            // comparison, #14719), so the retry stands only
                            // when the resolved seam binds back to THIS
                            // finding through the card's own join.
                            let named_seam = match &retried {
                                RepairSubjectOutcome::Seam(seam_id)
                                | RepairSubjectOutcome::Ineligible { seam_id, .. } => {
                                    Some(seam_id.as_str())
                                }
                                _ => None,
                            };
                            let binds_back = named_seam.is_some_and(|seam_id| {
                                candidate_seams
                                    .iter()
                                    .find(|entry| entry.seam.id().as_str() == seam_id)
                                    .is_some_and(|entry| {
                                        crate::app::repair_card_handoff::finding_for_seam(
                                            findings,
                                            entry,
                                            crate::analysis::repair_route::repair_packet_eligibility(
                                                entry,
                                            )
                                            .readiness
                                            .canonical_gap_id
                                            .as_deref(),
                                            candidate_seams,
                                        )
                                        .is_some_and(|bound| bound.id == finding.id)
                                    })
                            });
                            if binds_back {
                                outcome = retried;
                            }
                        }
                        // #11397: `ripr repair` also holds a start whose
                        // inline test target has uncommitted changes. Ask the
                        // same predicate so MCP names the CLI's cause instead
                        // of a producer-side fix-site gate.
                        let held = match &outcome {
                            RepairSubjectOutcome::Seam(seam_id) => held_by_seam
                                .entry(seam_id.clone())
                                .or_insert_with(|| {
                                    crate::app::task_first::held_inline_start_file(
                                        root,
                                        seam_id,
                                        candidate_seams,
                                    )
                                })
                                .clone()
                                .map(|file| (seam_id.clone(), file)),
                            _ => None,
                        };
                        match held {
                            Some((seam_id, file)) => SeamVerdict::Held {
                                file: file.clone(),
                                detail: format!(
                                    "the shared repair gate (`ripr repair`) names seam `{seam_id}` for this item and refuses it: {}",
                                    crate::app::task_first::held_inline_reason(&file)
                                ),
                            },
                            None => verdict_for(outcome, candidate_seams, findings, finding),
                        }
                    }
                };
                (finding.id.clone(), verdict)
            })
            .collect();
        Self {
            evaluated: true,
            by_finding,
        }
    }

    /// The verdict for one finding id. Once evaluated, a finding the
    /// evaluation did not cover is refused rather than admitted.
    pub(crate) fn verdict(&self, finding_id: &str) -> Option<SeamVerdict> {
        if !self.evaluated {
            return None;
        }
        Some(
            self.by_finding
                .get(finding_id)
                .cloned()
                .unwrap_or_else(|| SeamVerdict::Refused {
                    code: SEAM_NOT_FOUND,
                    detail: "the shared repair validator was not run for this finding".to_string(),
                }),
        )
    }
}

/// An admitted seam whose recommended edit target is its own inline test
/// module carries that module, read through the same predicate the CLI and
/// packet surfaces ask (`recommended_inline_test_module`), so MCP states the
/// confinement the edit cage will enforce rather than a parallel rule.
pub(crate) fn inline_verdict(seam_id: &str, candidate_seams: &[ClassifiedSeam]) -> SeamVerdict {
    let Some(entry) = candidate_seams
        .iter()
        .find(|entry| entry.seam.id().as_str() == seam_id)
    else {
        return SeamVerdict::Admitted;
    };
    let recommended = crate::output::agent_seam_packets::recommended_test_for(entry);
    // The producer-owned new-test proposal, through the one shared projection
    // (#13204), is read first (#13538): an InlineUnit proposal's file is the
    // seam's own production file, which also carries the owner's governed
    // inline region, so the inline check below would otherwise report the
    // proposal-only target as a plain inline module and the proposal fix site
    // (module-confined, and distinct from an existing inline test) would be
    // unreachable. Only a shared-gate `Proposed` target qualifies.
    let proposed = entry
        .evidence
        .new_test_target
        .as_ref()
        .and_then(crate::analysis::new_test_target::SelectedProposal::from_admission)
        .filter(|selected| {
            matches!(
                crate::analysis::repair_route::repair_packet_eligibility(entry)
                    .readiness
                    .target_selection,
                crate::analysis::repair_route::RepairTargetSelection::Proposed(_)
            ) && selected.file == recommended.file
        });
    if let Some(selected) = proposed {
        return SeamVerdict::AdmittedProposed(selected);
    }
    if let Some(module) =
        crate::output::agent_seam_packets::recommended_inline_test_module(entry, &recommended.file)
    {
        return SeamVerdict::AdmittedInline {
            file: recommended.file.clone(),
            module: module.to_string(),
        };
    }
    // The CLI edits the recommended *existing* related test; carry its file
    // so the finding-level fix site cannot name a different test.
    if recommended.target_kind
        == crate::output::agent_seam_packets::RecommendedTestTargetKind::ExistingTest
    {
        return SeamVerdict::AdmittedExisting {
            file: recommended.file,
        };
    }
    SeamVerdict::Admitted
}

fn verdict_for(
    outcome: RepairSubjectOutcome,
    candidate_seams: &[ClassifiedSeam],
    findings: &[Finding],
    item: &Finding,
) -> SeamVerdict {
    match outcome {
        RepairSubjectOutcome::Seam(seam_id) => {
            // The seam's target can build a packet while this changed
            // occurrence has no established start. Refuse before projecting
            // readiness into list, detail and the prepare transaction.
            if item.class == ExposureClass::NoStaticPath
                && let Some(entry) = candidate_seams
                    .iter()
                    .find(|entry| entry.seam.id().as_str() == seam_id)
                && crate::app::repair_card_handoff::bound_no_path_start_refusal(
                    findings,
                    entry,
                    candidate_seams,
                )
                .is_some_and(|bound| std::ptr::eq(bound, item))
            {
                return SeamVerdict::Refused {
                    code: SEAM_GATE_REFUSED,
                    detail: format!(
                        "the changed code at seam `{seam_id}` has no static test path, and the analysis did not establish that its owner is unreferenced in the workspace"
                    ),
                };
            }
            inline_verdict(&seam_id, candidate_seams)
        }
        RepairSubjectOutcome::Ineligible {
            seam_id,
            reason,
            kind,
        } => SeamVerdict::Refused {
            code: match kind {
                RefusalKind::AlreadyGripped => SEAM_ALREADY_GRIPPED,
                _ => SEAM_GATE_REFUSED,
            },
            detail: format!(
                "the shared repair gate (`ripr repair`) names seam `{seam_id}` for this item and refuses it: {reason}"
            ),
        },
        RepairSubjectOutcome::Ambiguous { seam_ids, .. } => SeamVerdict::Refused {
            code: SEAM_AMBIGUOUS,
            detail: format!(
                "the shared repair gate (`ripr repair`) resolves this item to {} seams and never picks one",
                seam_ids.len()
            ),
        },
        // #10718: the CLI's own words for an item that names no seam, so a
        // listed item that the inventory cannot resolve (a Python finding:
        // the seam inventory covers Rust files only) is refused with the same
        // cause on both surfaces instead of a bare "no classified seam".
        RepairSubjectOutcome::Unknown => SeamVerdict::Refused {
            code: SEAM_NOT_FOUND,
            detail: format!(
                "the shared repair gate (`ripr repair`) refuses this item: {}",
                crate::app::task_first::unknown_repair_item_reason(None, &item.id)
            ),
        },
    }
}
