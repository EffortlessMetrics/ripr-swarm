use crate::agent::loop_commands::display_path;
use crate::analysis_outcome::AnalysisOutcome;
use crate::app::Mode;
use crate::app::agent_brief::{
    AgentBriefResolvedWorkingSet, AgentBriefSelectedSeam, AgentBriefSelection,
    AgentBriefWhyNowConfidence, AgentBriefWhyNowReason,
};
use crate::app::causal_projection::{CausalDeltaArtifact, CausalDeltaSubject};
use crate::config::RiprConfig;
use crate::output::agent_seam_packets;
use crate::output::evidence_record::cross_language_test_target_unresolved;
use crate::output::gap_decision_ledger::GapRecord;
#[cfg(test)]
use crate::testing::cwd_placeholder::project_cwd_text;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

mod config_scope;
pub(crate) mod digest;
mod guidance;
mod markdown;
mod placement;
mod publish_plan;
mod render;
mod scope;
mod suppression;

pub(crate) use config_scope::{
    CONFIG_CHANGED_FILES, CONFIG_EXCLUDED_FILES, GITATTRIBUTES_EXCLUDED_FILES, ReviewConfigScope,
    config_scope_warnings,
};
pub(crate) use scope::ReviewCommentsAnalysisScope;
use scope::ReviewPlacement;
pub(crate) use suppression::{
    CheckOutputSuppressedFinding, ReviewCommentsSuppression, SUPPRESSED_BY_POLICY_REASON,
    check_output_suppressed_findings,
};

pub(crate) use placement::{
    displaced_seam_location, displaced_seam_prefix, is_test_like_path, normalize_path_text,
    placement_for, placement_json,
};
pub(crate) use render::display_paths;

use markdown::render_review_comments_markdown_value;
use publish_plan::{
    card_is_actionable, changed_reaching_tests, changed_test_paths, gap_record_cap_suppressed_json,
    review_warnings_json, suppressed_json, withheld_changed_gap_json,
};
use render::{
    analysis_scope_json, gap_record_comment_json, gap_record_dedupe_key,
    review_recommendation_json, seam_claimed_dedupe_keys,
};

#[cfg(test)]
use publish_plan::suggested_test_intent;
pub(crate) const UNAVAILABLE_TYPESCRIPT_PACKAGE_ROOT: &str = "unavailable_typescript_package_root";
pub(crate) const PACKAGE_ROOT_RECOVERY: &str =
    "Restore the package directory under the selected root and regenerate the gap ledger.";

pub(crate) const REVIEW_COMMENTS_SCHEMA_VERSION: &str = "0.1";
pub(crate) const DEFAULT_REVIEW_MAX_INLINE_COMMENTS: usize = 3;
pub(crate) const DEFAULT_REVIEW_MAX_SUMMARY_ITEMS: usize = 10;
/// Owner functions listed in `unresolved_omitted_seams_by_owner`. Above this
/// the key is left out.
const MAX_UNRESOLVED_OMISSION_OWNERS: usize = 1000;

// Closed selection-reason vocabulary (SPEC-0068). No free-text reason outside this set
// may ship on the working-set selection path without amending the spec.
pub(crate) const SUMMARY_REASON_INLINE_CAP_REACHED: &str = "inline_comment_cap_reached";
pub(crate) const SUMMARY_REASON_NO_SAFE_PLACEMENT: &str = "no_safe_changed_line_placement";
pub(crate) const SUMMARY_REASON_NAVIGATION_ONLY_CROSS_LANGUAGE: &str =
    "navigation_only_cross_language_target";

pub(crate) struct ReviewCommentsRenderContext<'a> {
    pub(crate) root: &'a Path,
    pub(crate) base: &'a str,
    pub(crate) head: &'a str,
    pub(crate) mode: &'a Mode,
    pub(crate) config: &'a RiprConfig,
    /// Explicit `--suppression-policy` and/or `--check-output` suppressions
    /// (#13895). `None` applies nothing.
    pub(crate) suppression: Option<&'a ReviewCommentsSuppression>,
}

#[cfg(test)]
pub(crate) fn render_review_comments_json(
    root: &Path,
    base: &str,
    head: &str,
    mode: &Mode,
    config: &RiprConfig,
    working_set: &AgentBriefResolvedWorkingSet,
    selection: &AgentBriefSelection<'_>,
) -> Result<String, String> {
    let analysis_scope =
        ReviewCommentsAnalysisScope::from_working_set(working_set, selection.returned);
    let context = ReviewCommentsRenderContext {
        root,
        base,
        head,
        mode,
        config,
        suppression: None,
    };
    render_review_comments_json_with_scope(&context, working_set, selection, &analysis_scope, None)
}

/// [`render_review_comments_json_for_subject`] for a caller that has only
/// revision names: they are resolved here, at render time.
#[cfg(test)]
pub(crate) fn render_review_comments_json_with_scope(
    context: &ReviewCommentsRenderContext<'_>,
    working_set: &AgentBriefResolvedWorkingSet,
    selection: &AgentBriefSelection<'_>,
    analysis_scope: &ReviewCommentsAnalysisScope,
    analysis_outcome: Option<&AnalysisOutcome>,
) -> Result<String, String> {
    let subject = CausalDeltaSubject::resolve(context.root, context.base, context.head);
    render_review_comments_json_for_subject(
        context,
        working_set,
        selection,
        analysis_scope,
        analysis_outcome,
        subject.as_ref(),
    )
}

/// Render the guidance document. `causal_subject` names the commits the run
/// analyzed, resolved once when the run started (#18667): the workspace
/// canonical delta is applied only when it records those commits.
pub(crate) fn render_review_comments_json_for_subject(
    context: &ReviewCommentsRenderContext<'_>,
    working_set: &AgentBriefResolvedWorkingSet,
    selection: &AgentBriefSelection<'_>,
    analysis_scope: &ReviewCommentsAnalysisScope,
    analysis_outcome: Option<&AnalysisOutcome>,
    causal_subject: Option<&CausalDeltaSubject>,
) -> Result<String, String> {
    let (causal_projection, causal_projection_warning) =
        load_causal_projection_for_review(context.root, causal_subject);
    let mut comments = Vec::new();
    let mut summary_only = Vec::new();
    let mut suppressed = Vec::new();
    let changed_test_paths = changed_test_paths(working_set);
    // Resolved diff attribution owns disclosure, including an empty test set.
    // Keep legacy grouping separate for suppression and unattributed callers.
    let test_changes = working_set.changed_tests.as_ref();
    let unchanged_tests = test_changes.map_or_else(
        || changed_test_paths.is_empty(),
        |changes| changes.files.is_empty() && !changes.unresolved,
    );
    let mut actionable = selection
        .top_seams
        .iter()
        .filter(|selected| {
            selected.why_now.reason != AgentBriefWhyNowReason::RepoActionableFallback
        })
        .collect::<Vec<_>>();
    // The inline and summary slots are few. A gap with a named missing check
    // takes them before a card that can only say RIPR has nothing to suggest;
    // the brief's own order (file path as the last tiebreak) must not decide
    // which of the two the author sees. Stable, so each group keeps its rank.
    actionable.sort_by_key(|selected| !card_is_actionable(selected.seam));
    let suppressed_repo_fallback = !selection.top_seams.is_empty() && actionable.is_empty();
    let mut warnings = if suppressed_repo_fallback {
        selection
            .warnings
            .iter()
            .filter(|warning| !warning.contains("omitted by the brief cap"))
            .cloned()
            .collect::<Vec<_>>()
    } else {
        selection.warnings.clone()
    };
    if test_changes.is_some_and(|changes| changes.unresolved) {
        warnings.push("Test-edit attribution is unresolved for part of the diff; unchanged tests are not established.".to_string());
    }
    if suppressed_repo_fallback {
        warnings.push(
            "repo-actionable fallback seams were suppressed because PR guidance requires a changed working-set match"
                .to_string(),
        );
    }
    if let Some(warning) = causal_projection_warning {
        warnings.push(warning);
    }

    // #13895: one suppression decision, from the shared policy matcher. A
    // suppressed seam leaves the inline comment and summary slots and stays
    // visible in `suppressed`, which `gate evaluate` reads as non-blocking.
    // Suppression runs after the brief cap, so a suppressed seam still uses
    // a cap slot (disclosed in SPEC-0007 and CONFIGURATION.md).
    let mut cut = selection.cut_scoped_seams.iter().collect::<Vec<_>>();
    if let Some(policy) = context.suppression {
        let seams = actionable
            .iter()
            .chain(&cut)
            .map(|selected| selected.seam)
            .collect::<Vec<_>>();
        let resolved = policy.resolve(context.root, &seams);
        warnings.extend(resolved.warnings);
        let mut keep = |selected: &&AgentBriefSelectedSeam<'_>| {
            let Some(message) = resolved.by_seam.get(selected.seam.seam.id().as_str()) else {
                return true;
            };
            suppressed.push(suppressed_json(
                selected,
                SUPPRESSED_BY_POLICY_REASON,
                message,
            ));
            false
        };
        actionable.retain(&mut keep);
        cut.retain(&mut keep);
    }

    let cards = ReviewCardSource {
        context,
        working_set,
        causal_projection: causal_projection.as_ref(),
        test_changes,
        changed_test_paths: &changed_test_paths,
    };
    for selected in actionable.iter().take(DEFAULT_REVIEW_MAX_SUMMARY_ITEMS) {
        match cards.card_for(selected) {
            ReviewCard::Suppressed(row) => suppressed.push(row),
            ReviewCard::NavigationOnly(item) => summary_only.push(item),
            ReviewCard::Placed(mut comment, Some(placement))
                if comments.len() < DEFAULT_REVIEW_MAX_INLINE_COMMENTS =>
            {
                comment["placement"] = placement_json(&placement);
                comments.push(comment);
            }
            ReviewCard::Placed(item, placement) => {
                summary_only.push(summary_item(item, placement.as_ref()));
            }
        }
    }

    // #21204: a changed seam past the cap keeps its full card, so the gate
    // judges it exactly as it judges a `summary_only` item. The card stays in
    // `suppressed`: no comment or summary slot is spent on it.
    let mut cap_itemized = 0usize;
    for selected in &cut {
        let mut item = match cards.card_for(selected) {
            ReviewCard::Suppressed(row) => {
                suppressed.push(row);
                continue;
            }
            ReviewCard::NavigationOnly(item) => item,
            ReviewCard::Placed(item, placement) => summary_item(item, placement.as_ref()),
        };
        item["reason"] = json!("summary_cap");
        item["message"] = json!("The PR guidance summary item cap was reached.");
        suppressed.push(item);
        cap_itemized += 1;
    }
    // The brief cap already bounds `top_seams` to this limit; a longer list
    // handed to the renderer is bounded here, as bare rows.
    for selected in actionable.iter().skip(DEFAULT_REVIEW_MAX_SUMMARY_ITEMS) {
        suppressed.push(suppressed_json(
            selected,
            "summary_cap",
            "The PR guidance summary item cap was reached.",
        ));
    }
    // Changed-scope gap seams withheld as static limitations are itemized,
    // not dropped: `ripr check` can still list them, and the gate reads this
    // lane, so each one is evaluated under its named reason (#13892).
    suppressed.extend(
        selection
            .withheld_changed_gaps
            .iter()
            .map(withheld_changed_gap_json),
    );

    let mut scope_json = analysis_scope_json(analysis_scope);
    // Seams dropped by the brief cap are absent from this document without
    // being evaluated as resolved (#9301).
    // Always emitted (0 when none) so a consumer can tell "nothing omitted"
    // from a producer that predates the disclosure.
    scope_json["cap_omitted_seams"] = json!(selection.omitted_by_cap);
    // #21204: how many of them `suppressed` itemizes with a full card, and
    // how many it does not (outside the changed code, so they cannot be
    // placed on it, or listed under another suppression reason).
    if selection.omitted_by_cap > 0 {
        let itemized = cap_itemized.min(selection.omitted_by_cap);
        scope_json["cap_omitted_seams_itemized"] = json!(itemized);
        scope_json["cap_omitted_seams_not_itemized"] = json!(selection.omitted_by_cap - itemized);
    }
    // #17806: whether the cap can have dropped a seam on a changed line.
    // Emitted only with a nonzero cap so other documents stay byte-stable.
    if selection.omitted_by_cap > 0 {
        scope_json["cap_omitted_seams_may_include_changed_lines"] =
            json!(cap_may_omit_changed_line_seams(selection, working_set));
    }
    scope_json["omitted_by_policy"] = json!(selection.omitted_by_policy);
    // #14082: the part of the policy omissions ripr could not judge. Emitted
    // only when nonzero so documents with nothing withheld stay byte-stable.
    if selection.omitted_static_limited > 0 {
        scope_json["static_limited_omitted_seams"] = json!(selection.omitted_static_limited);
        // #20321: that count covers the whole diff scope. Name the changed
        // functions none of those seams sits in, so the inline-comment plan
        // can tell a judged function from one it knows nothing about. Absent
        // when there is none, including when owner spans were not resolved.
        let judged = selection
            .fully_judged_changed_functions
            .iter()
            .filter(|function| !placement::is_test_like_path(Path::new(&function.file)))
            .map(|function| {
                json!({
                    "file": function.file,
                    "owner": function.owner,
                    "start_line": function.start_line,
                    "end_line": function.end_line,
                })
            })
            .collect::<Vec<_>>();
        if !judged.is_empty() {
            scope_json["fully_judged_changed_functions"] = json!(judged);
        }
    }
    // #18050: the strongly gripped part of the policy omissions was
    // evaluated, so baseline diff may read an absent entry as resolved when
    // it is the only policy omission. Emitted only when nonzero.
    if selection.omitted_strongly_gripped > 0 {
        scope_json["strongly_gripped_omitted_seams"] = json!(selection.omitted_strongly_gripped);
    }
    // #21190: which functions hold the other policy omissions, so baseline
    // diff can resolve an absent entry in any other function. Left out when
    // there are too many to list; baseline diff then resolves nothing.
    let owners = &selection.omitted_unresolved_owners;
    if !owners.is_empty() && owners.len() <= MAX_UNRESOLVED_OMISSION_OWNERS {
        scope_json["unresolved_omitted_seams_by_owner"] = json!(owners);
        scope_json["unresolved_omitted_new_owners"] =
            json!(selection.omitted_unresolved_new_owners);
    }
    let value = json!({
        "schema_version": REVIEW_COMMENTS_SCHEMA_VERSION,
        "tool": "ripr",
        "status": if analysis_outcome.is_some_and(|outcome| !outcome.kind.is_complete()) {
            "incomplete"
        } else {
            "advisory"
        },
        "root": display_path(context.root),
        "base": context.base,
        "head": context.head,
        "mode": context.mode.as_str(),
        "analysis_scope": scope_json,
        "rendering_limits": {
            "max_inline_comments": DEFAULT_REVIEW_MAX_INLINE_COMMENTS,
            "max_summary_items": DEFAULT_REVIEW_MAX_SUMMARY_ITEMS,
        },
        "summary": {
            "comments": comments.len(),
            "summary_only": summary_only.len(),
            "suppressed": suppressed.len(),
            "unchanged_tests": unchanged_tests,
        },
        "comments": comments,
        "summary_only": summary_only,
        "suppressed": suppressed,
        "warnings": review_warnings_json(&warnings),
        "limits_note": "Advisory static evidence only; no automatic edits, generated tests, runtime mutation execution, or CI blocking.",
    });
    let mut value = value;
    if let Some(outcome) = analysis_outcome
        && let Some(object) = value.as_object_mut()
    {
        object.insert(
            "analysis_outcome".to_string(),
            json!({
                "analysis_complete": outcome.kind.is_complete(),
                "outcome": outcome,
            }),
        );
    }
    if let Some(projection) = &causal_projection
        && let Some(object) = value.as_object_mut()
    {
        projection.insert_comparison_fields(object);
    }

    super::json::render_pretty(&value, "review comments")
}

/// What one selected seam becomes in the guidance document.
enum ReviewCard {
    /// Listed in `suppressed` under its own reason; no card.
    Suppressed(Value),
    /// A summary-only card whose test target is another language: no placement.
    NavigationOnly(Value),
    /// A card and the changed line it can be placed on, if any.
    Placed(Value, Option<ReviewPlacement>),
}

fn summary_item(mut item: Value, placement: Option<&ReviewPlacement>) -> Value {
    match placement {
        Some(placement) => {
            item["placement"] = placement_json(placement);
            item["summary_reason"] = json!(SUMMARY_REASON_INLINE_CAP_REACHED);
        }
        None => {
            item["placement"] = Value::Null;
            item["summary_reason"] = json!(SUMMARY_REASON_NO_SAFE_PLACEMENT);
        }
    }
    item
}

/// What every card of one render reads, so a seam past the cap (#21204) is
/// built exactly like a listed one.
struct ReviewCardSource<'a> {
    context: &'a ReviewCommentsRenderContext<'a>,
    working_set: &'a AgentBriefResolvedWorkingSet,
    causal_projection: Option<&'a CausalDeltaArtifact>,
    test_changes: Option<&'a crate::analysis::DiffTestChanges>,
    changed_test_paths: &'a [String],
}

impl ReviewCardSource<'_> {
    fn card_for(&self, selected: &AgentBriefSelectedSeam<'_>) -> ReviewCard {
        let mut recommendation = review_recommendation_json(
            self.context.root,
            self.context.base,
            self.context.mode,
            self.context.config,
            selected,
            self.causal_projection,
        );
        // Per-card evidence that this PR changed a test reaching the owner.
        // The gate reads this, never the PR-wide `unchanged_tests` flag, to
        // keep a candidate advisory (#13893). Omitted when none qualifies;
        // the gate treats a missing field as "no waiver".
        let reaching = changed_reaching_tests(self.context.root, selected.seam, self.test_changes);
        if !reaching.is_empty() {
            recommendation["changed_reaching_tests"] = json!(reaching);
        }
        if cross_language_test_target_unresolved(selected.seam) {
            let mut item = recommendation;
            item["placement"] = Value::Null;
            item["summary_reason"] = json!(SUMMARY_REASON_NAVIGATION_ONLY_CROSS_LANGUAGE);
            return ReviewCard::NavigationOnly(item);
        }
        let recommended_test = agent_seam_packets::recommended_test_for(selected.seam);
        // Test-file proximity does not resolve a producer-owned open seam.
        // Keep its recommendation and existing confidence/repair limitations.
        if !selected.seam.class.is_headline_eligible()
            && self
                .changed_test_paths
                .iter()
                .any(|path| path == &normalize_path_text(Path::new(&recommended_test.file)))
        {
            return ReviewCard::Suppressed(suppressed_json(
                selected,
                "nearby_test_changed",
                "A nearby recommended test file changed in this pull request.",
            ));
        }
        ReviewCard::Placed(recommendation, placement_for(selected, self.working_set))
    }
}

/// Render free-text selection warnings as schema-conformant warning objects.
///
/// The review-comments schema (`schemas/ripr/review-comments.schema.json`)
/// requires each `warnings` entry to be an object `{ kind, message }` with `kind`
/// drawn from a fixed enum. The selection layer carries warnings as plain strings
/// (latency/cap notes), so we wrap each as `kind: "other"` — the schema's
/// catch-all for general analysis notes. Empty strings are dropped (the schema
/// requires a non-empty `message`). This keeps the emitted JSON valid even when a
/// warning fires (e.g. a bounded-latency note on a slow runner), instead of
/// emitting a bare string that fails the `--check` contract.
pub(crate) fn render_gap_record_review_comments_json(
    root: &Path,
    base: &str,
    head: &str,
    mode: &Mode,
    gap_ledger_path: &str,
    records: &[GapRecord],
) -> Result<String, String> {
    render_gap_record_review_comments_json_with_outcome(
        root,
        base,
        head,
        mode,
        gap_ledger_path,
        records,
        None,
    )
}

/// The ledger's `analysis_outcome` projection, when it is one: an object
/// whose `analysis_complete` is a boolean and whose `outcome` is an object.
/// Anything else is dropped, so a consumer reads the document as it would
/// without the field (not complete).
pub(crate) fn gap_ledger_analysis_outcome(ledger: &Value) -> Option<Value> {
    let projection = ledger.get("analysis_outcome")?;
    (projection
        .get("analysis_complete")
        .is_some_and(Value::is_boolean)
        && projection.get("outcome").is_some_and(Value::is_object))
    .then(|| projection.clone())
}

/// [`render_gap_record_review_comments_json`] carrying the source ledger's
/// `analysis_outcome` projection (#17926). The ledger records are the whole
/// result of the analysis that wrote them, so a summary reader can tell a
/// finished PR ledger with no records from an analysis that did not finish.
///
/// The revisions are resolved here, at render time. A `review-comments` run
/// uses [`render_gap_record_review_comments_json_for_subject`] with the
/// commits it resolved when it started.
pub(crate) fn render_gap_record_review_comments_json_with_outcome(
    root: &Path,
    base: &str,
    head: &str,
    mode: &Mode,
    gap_ledger_path: &str,
    records: &[GapRecord],
    analysis_outcome: Option<&Value>,
) -> Result<String, String> {
    let subject = CausalDeltaSubject::resolve(root, base, head);
    render_gap_record_review_comments_json_bound(
        &GapRecordReviewInput {
            root,
            base,
            head,
            mode,
            gap_ledger_path,
            records,
            analysis_outcome,
        },
        subject.as_ref(),
    )
}

/// The gap-ledger guidance document for a `review-comments` run.
/// `causal_subject` names the commits the run resolved once when it started
/// (#18667): the workspace canonical delta is applied only when it records
/// those commits. `context` supplies the root, revision names and mode.
pub(crate) fn render_gap_record_review_comments_json_for_subject(
    context: &ReviewCommentsRenderContext<'_>,
    gap_ledger_path: &str,
    records: &[GapRecord],
    analysis_outcome: Option<&Value>,
    causal_subject: Option<&CausalDeltaSubject>,
) -> Result<String, String> {
    render_gap_record_review_comments_json_bound(
        &GapRecordReviewInput {
            root: context.root,
            base: context.base,
            head: context.head,
            mode: context.mode,
            gap_ledger_path,
            records,
            analysis_outcome,
        },
        causal_subject,
    )
}

/// What one gap-ledger guidance render reads, apart from the commits its
/// canonical delta must record.
struct GapRecordReviewInput<'a> {
    root: &'a Path,
    base: &'a str,
    head: &'a str,
    mode: &'a Mode,
    gap_ledger_path: &'a str,
    records: &'a [GapRecord],
    analysis_outcome: Option<&'a Value>,
}

fn render_gap_record_review_comments_json_bound(
    input: &GapRecordReviewInput<'_>,
    causal_subject: Option<&CausalDeltaSubject>,
) -> Result<String, String> {
    let GapRecordReviewInput {
        root,
        base,
        head,
        mode,
        gap_ledger_path,
        records,
        analysis_outcome,
    } = *input;
    let (causal_projection, causal_projection_warning) =
        load_causal_projection_for_review(root, causal_subject);
    let mut comments = Vec::new();
    let mut summary_only = Vec::new();
    let mut suppressed = Vec::new();
    let mut seen_dedupe = BTreeSet::new();
    let analysis_scope = ReviewCommentsAnalysisScope::gap_ledger_artifact(records);
    let seam_claimed_dedupe = seam_claimed_dedupe_keys(root, gap_ledger_path, records);

    // A seam-carrying card that wins a shared dedupe key takes the ledger
    // slot of the first seamless record that yielded the key to it, so the
    // caps below cannot drop the key's only card (#4524).
    let mut yielded_slot = BTreeMap::new();
    let mut rendered = Vec::new();
    let mut ordered_suppressed = Vec::new();
    for (index, record) in records.iter().enumerate() {
        match gap_record_comment_json(
            root,
            gap_ledger_path,
            record,
            &mut seen_dedupe,
            &seam_claimed_dedupe,
            causal_projection.as_ref(),
        ) {
            Ok(comment) => {
                let slot = comment
                    .get("dedupe_key")
                    .and_then(Value::as_str)
                    .and_then(|key| yielded_slot.get(key))
                    .copied()
                    .unwrap_or(index);
                rendered.push((slot, record, comment));
            }
            Err(suppressed_item) => {
                if suppressed_item["reason"] == "duplicate_dedupe_fingerprint"
                    && let Some(key) = gap_record_dedupe_key(record)
                    && seam_claimed_dedupe.contains(key)
                {
                    yielded_slot.entry(key.to_string()).or_insert(index);
                }
                ordered_suppressed.push((index, suppressed_item));
            }
        }
    }
    rendered.sort_by_key(|(slot, _, _)| *slot);
    for (slot, record, comment) in rendered {
        if comments.len() < DEFAULT_REVIEW_MAX_INLINE_COMMENTS {
            comments.push(comment);
        } else if summary_only.len() < DEFAULT_REVIEW_MAX_SUMMARY_ITEMS {
            let mut item = comment;
            item["summary_reason"] = json!(SUMMARY_REASON_INLINE_CAP_REACHED);
            summary_only.push(item);
        } else {
            ordered_suppressed.push((slot, gap_record_cap_suppressed_json(record)));
        }
    }
    ordered_suppressed.sort_by_key(|(slot, _)| *slot);
    suppressed.extend(ordered_suppressed.into_iter().map(|(_, item)| item));

    let mut scope_json = analysis_scope_json(&analysis_scope);
    let cap_omitted = suppressed
        .iter()
        .filter(|item| item.get("reason").and_then(Value::as_str) == Some("summary_cap"))
        .count() as u64;
    scope_json["cap_omitted_seams"] = json!(cap_omitted);
    if cap_omitted > 0 {
        scope_json["cap_omitted_seams_may_include_changed_lines"] = json!(true);
    }

    let value = json!({
        "schema_version": REVIEW_COMMENTS_SCHEMA_VERSION,
        "tool": "ripr",
        "status": "advisory",
        "root": display_path(root),
        "base": base,
        "head": head,
        "mode": mode.as_str(),
        "inputs": {
            "gap_ledger": gap_ledger_path
        },
        "analysis_scope": scope_json,
        "rendering_limits": {
            "max_inline_comments": DEFAULT_REVIEW_MAX_INLINE_COMMENTS,
            "max_summary_items": DEFAULT_REVIEW_MAX_SUMMARY_ITEMS,
        },
        "summary": {
            "comments": comments.len(),
            "summary_only": summary_only.len(),
            "suppressed": suppressed.len(),
            "unchanged_tests": true,
        },
        "comments": comments,
        "summary_only": summary_only,
        "suppressed": suppressed,
        "warnings": causal_projection_warning
            .iter()
            .map(|warning| json!({"kind": "other", "message": warning}))
            .collect::<Vec<_>>(),
        "limits_note": "Advisory static evidence only; gap-ledger repair cards do not edit source, generate tests, run mutation testing, or change CI/gate authority.",
    });
    let mut value = value;
    if let Some(projection) = analysis_outcome
        && let Some(object) = value.as_object_mut()
    {
        if projection["analysis_complete"] == false {
            object.insert("status".to_string(), json!("incomplete"));
        }
        object.insert("analysis_outcome".to_string(), projection.clone());
    }
    if let Some(projection) = &causal_projection
        && let Some(object) = value.as_object_mut()
    {
        projection.insert_comparison_fields(object);
    }

    super::json::render_pretty(&value, "gap-ledger review comments")
}

/// Bind the workspace canonical delta to the commits this run analyzes
/// (#18061). The caller resolves them once and passes them in; resolving the
/// revision names again here could name a later commit than the one the
/// guidance was built from (#18667).
fn load_causal_projection_for_review(
    root: &Path,
    subject: Option<&CausalDeltaSubject>,
) -> (Option<CausalDeltaArtifact>, Option<String>) {
    CausalDeltaArtifact::load_optional(root, subject)
}

#[cfg(test)]
pub(crate) fn render_review_comments_markdown(
    root: &Path,
    base: &str,
    head: &str,
    mode: &Mode,
    config: &RiprConfig,
    working_set: &AgentBriefResolvedWorkingSet,
    selection: &AgentBriefSelection<'_>,
) -> String {
    let analysis_scope =
        ReviewCommentsAnalysisScope::from_working_set(working_set, selection.returned);
    let context = ReviewCommentsRenderContext {
        root,
        base,
        head,
        mode,
        config,
        suppression: None,
    };
    render_review_comments_markdown_with_scope(
        &context,
        working_set,
        selection,
        &analysis_scope,
        None,
    )
}

#[cfg(test)]
pub(crate) fn render_review_comments_markdown_with_scope(
    context: &ReviewCommentsRenderContext<'_>,
    working_set: &AgentBriefResolvedWorkingSet,
    selection: &AgentBriefSelection<'_>,
    analysis_scope: &ReviewCommentsAnalysisScope,
    analysis_outcome: Option<&AnalysisOutcome>,
) -> String {
    let Ok(rendered) = render_review_comments_json_with_scope(
        context,
        working_set,
        selection,
        analysis_scope,
        analysis_outcome,
    ) else {
        return "# RIPR PR Guidance\n\nUnable to render PR guidance.\n".to_string();
    };
    render_review_comments_markdown_from_json(context, &rendered, false)
}

pub(crate) fn render_review_comments_markdown_from_json(
    context: &ReviewCommentsRenderContext<'_>,
    rendered: &str,
    python_changed: bool,
) -> String {
    let Ok(value) = serde_json::from_str::<Value>(rendered) else {
        return "# RIPR PR Guidance\n\nUnable to parse rendered PR guidance.\n".to_string();
    };

    render_review_comments_markdown_value(
        context.root,
        context.base,
        context.head,
        context.mode,
        &value,
        python_changed,
    )
}

#[cfg(test)]
pub(crate) fn render_gap_record_review_comments_markdown(
    root: &Path,
    base: &str,
    head: &str,
    mode: &Mode,
    gap_ledger_path: &str,
    records: &[GapRecord],
    analysis_outcome: Option<&Value>,
) -> String {
    let Ok(rendered) = render_gap_record_review_comments_json_with_outcome(
        root,
        base,
        head,
        mode,
        gap_ledger_path,
        records,
        analysis_outcome,
    ) else {
        return "# RIPR PR Guidance\n\nUnable to render gap-ledger PR guidance.\n".to_string();
    };
    let Ok(value) = serde_json::from_str::<Value>(&rendered) else {
        return "# RIPR PR Guidance\n\nUnable to parse rendered gap-ledger PR guidance.\n"
            .to_string();
    };
    render_review_comments_markdown_value(root, base, head, mode, &value, false)
}

pub(crate) fn gap_ledger_analysis_scope_json(
    records: &[crate::output::gap_decision_ledger::GapRecord],
    coverage: Option<&Value>,
    refusal: &[String],
    owner_opt_outs: Option<&Value>,
) -> Value {
    let mut scope = if let Some(coverage) = coverage {
        let mut scope = json!({
            "scope": "rust_workspace_complete",
            "run_status": "complete",
            "basis": "repo_exposure_complete_run",
            "corpus": coverage.get("corpus").cloned().unwrap_or(Value::Null),
            "records_total": records.len(),
            "records_digest": coverage.get("records_digest").cloned().unwrap_or(Value::Null),
            "downstream_consumable": true,
        });
        // #10166: admitted without comparing machine-level Cargo setup; say so
        // beside the scope, additive and absent on the same-path route.
        if coverage
            .get(crate::output::gap_source_subject::IN_TREE_ONLY_KEY)
            .and_then(Value::as_bool)
            == Some(true)
        {
            scope["workspace_inputs_compared"] = json!("in_tree_only");
            scope["workspace_inputs_note"] =
                json!(crate::output::gap_source_subject::IN_TREE_ONLY_NOTE);
        }
        scope
    } else {
        let mut scope =
            analysis_scope_json(&ReviewCommentsAnalysisScope::gap_ledger_artifact(records));
        // Why a disclosed workspace coverage was refused (additive, inert to
        // consumers): the input classes that differ from the ledger's disclosure.
        if !refusal.is_empty() {
            scope["coverage_refused"] = json!(refusal);
        }
        scope
    };
    // #14898: what the analyzed scope withheld by an owner opt-out, verbatim
    // from the ledger. A baseline entry it names is withheld, not resolved.
    if let Some(disclosure) = owner_opt_outs {
        scope["owner_opt_outs"] = disclosure.clone();
    }
    scope
}

pub(crate) const LLM_PROMPT_VERIFY_SENTENCE: &str = "Verify with ripr agent verify.";

/// Whether the brief cap can have dropped a seam that a card would place on
/// a changed line (#17806, #21204): a seam on a changed line, or one in a
/// function the diff edits, which is placed on that function's changed line.
/// Only placed cards can block the gate, so this is also whether the cap can
/// hide a blocking candidate.
///
/// The selection ranks explicit, changed-line, changed-function and
/// edited-related-test seams ahead of every other why-now reason, and a seam
/// in an edited function always gets one of those reasons. A cap or retention
/// drop removes only seams ranked at or below the last one kept. So when the
/// last kept seam has a later reason, no such seam was dropped. A retention
/// overflow, a selection with nothing kept, or a changed line inside a nested
/// function (whose outer function's seams are placed too, under any reason)
/// keeps the conservative reading.
fn cap_may_omit_changed_line_seams(
    selection: &AgentBriefSelection<'_>,
    working_set: &AgentBriefResolvedWorkingSet,
) -> bool {
    selection
        .warnings
        .iter()
        .any(|warning| warning == crate::app::agent_brief::RETENTION_OVERFLOW_WARNING)
        || outer_function_spans_a_change(working_set)
        || selection.top_seams.last().is_none_or(|last| {
            matches!(
                (last.why_now.reason, last.why_now.confidence),
                (
                    AgentBriefWhyNowReason::ExplicitSeamId
                        | AgentBriefWhyNowReason::ChangedLineIntersectsSeam
                        | AgentBriefWhyNowReason::ChangedOwnerFunction,
                    _
                ) | (
                    AgentBriefWhyNowReason::ChangedTestForRelatedSeam,
                    AgentBriefWhyNowConfidence::High
                )
            )
        })
}

/// Whether a changed line sits in a function nested inside another one. The
/// outer function is then not the line's owner, so its seams get no
/// changed-function reason, yet `placement_for` still places them on that
/// line (`same_file_changed_line`).
fn outer_function_spans_a_change(working_set: &AgentBriefResolvedWorkingSet) -> bool {
    working_set.enclosing_owners.iter().any(|enclosing| {
        !placement::is_test_like_path(&enclosing.file)
            && !working_set.changed_owners.iter().any(|owner| {
                owner.file == enclosing.file
                    && owner.line == enclosing.line
                    && owner.owner == enclosing.owner
            })
    })
}

#[cfg(test)]
mod tests;
