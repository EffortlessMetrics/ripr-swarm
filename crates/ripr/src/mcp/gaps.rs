//! Canonical gap-item projection for the MCP adapter.
//!
//! A [`GapItem`] is the MCP-facing view of one producer-owned
//! [`crate::domain::Finding`]. The projection is built once when a completed
//! snapshot is committed; MCP never re-runs classification, ranking, or
//! evidence production. List responses carry only the small summary document;
//! the complete bounded evidence document is served lazily by
//! `ripr_get_gap` / `ripr://gap/{canonical_id}`.

pub(crate) mod full_record;

use super::repair_admission::{SeamAdmission, SeamVerdict};
use super::workspace::{AttemptFailure, CODE_INVALID_ARGUMENT};
use crate::domain::Finding;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::path::Path;

pub(crate) const GAP_LIST_SCHEMA_VERSION: &str = "ripr-mcp-gap-list-v5";
pub(crate) const GAP_SCHEMA_VERSION: &str = "ripr-mcp-gap-v1";
pub(crate) const LIMITATION_SCHEMA_VERSION: &str = "ripr-mcp-gap-limitation-v1";
/// Typed kind of a limitation document that names no limiting producer fact.
pub(crate) const LIMITATION_NONE_ESTABLISHED: &str = "no_limitation_established";

/// `ripr_get_gap` / `ripr://gap/{canonical_id}` never authorizes an
/// edit by itself: the readiness block reports the producer repair-readiness
/// facts projected at snapshot commit time, and `ripr_prepare_repair` (#3090)
/// is the only route that binds a repair transaction — and only when every
/// readiness gate is established.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct RepairFixSite {
    pub(crate) test_name: String,
    pub(crate) file: String,
    pub(crate) line: usize,
    pub(crate) oracle: Option<String>,
    pub(crate) oracle_kind: &'static str,
    /// Wire strength of the fix-site test's oracle: `strong` for an
    /// already-pinning test, a weaker grade for the weak test a named-missing
    /// discriminator repair targets (the new test goes beside it; the edit
    /// cage keeps it byte-identical).
    pub(crate) oracle_strength: &'static str,
    /// The governed inline `#[cfg(test)]` module the repair is confined to,
    /// when the fix site is the seam's own production file (#5516). `None`
    /// for a test-surface fix site.
    pub(crate) inline_test_module: Option<String>,
    /// The producer-owned new-test proposal kind (`integration` or
    /// `inline_unit`) when this fix site is the shared gate's proposal target
    /// rather than an existing test (#13538). `test_name`, `line` and `oracle`
    /// are then placeholders (empty, 0, `None`): there is no test yet.
    pub(crate) new_test_kind: Option<&'static str>,
}

impl RepairFixSite {
    /// The fix-site shape of the shared gate's proposal target, or `None` when
    /// the proposal cannot be confined the way the edit cage confines it: an
    /// integration proposal must sit on a shared test-surface path and an
    /// inline proposal must name its one governed module. Fail-closed: this
    /// only ever narrows what the shared verdict admitted.
    fn from_proposal(
        selected: &crate::analysis::new_test_target::SelectedProposal,
    ) -> Option<Self> {
        use crate::analysis::new_test_target::NewTestKind;
        let (kind, inline_test_module) = match (selected.kind, &selected.module) {
            _ if !crate::analysis::new_test_target::is_plain_relative_path(&selected.file) => {
                return None;
            }
            (NewTestKind::Integration, None)
                if crate::analysis::new_test_target::is_integration_test_file_shape(
                    &selected.file,
                ) && crate::analysis::is_test_surface_path(&selected.file) =>
            {
                ("integration", None)
            }
            (NewTestKind::InlineUnit, Some(module)) => ("inline_unit", Some(module.clone())),
            _ => return None,
        };
        Some(Self {
            test_name: String::new(),
            file: selected.file.clone(),
            line: 0,
            oracle: None,
            oracle_kind: "none",
            oracle_strength: "none",
            inline_test_module,
            new_test_kind: Some(kind),
        })
    }
}

/// Producer-fact repair readiness for one canonical item, computed once when
/// the snapshot is committed. The evaluation is a fail-closed conjunction of
/// producer facts already on the finding; MCP never upgrades a missing fact
/// and never runs its own classification:
///
/// 1. candidate actionability — the shared `#3281` predicate
///    [`Finding::is_candidate_actionable`];
/// 2. an established discriminator — the canonical gap names a non-empty
///    normalized discriminator, and any producer-named missing discriminator
///    sits on a weakly exposed finding, where the named value is the repair
///    target (#8717). A producer that names its missing discriminators on
///    any other class refuses as `missing_discriminator`; a finding whose
///    canonical gap was withheld behind the finding's own typed static
///    limitation refuses as
///    `static_limitation`; only a producer that names no missing
///    discriminator and populates no canonical gap at all for the language
///    refuses as `discriminator_not_populated_for_language`, so one document
///    cannot contradict its own `discriminator_availability` block (#5268);
/// 3. an established fix site — a strong, high-confidence directly-related
///    test, on a path the shared edit-cage test-surface predicate accepts;
///    for a weakly exposed finding that names its missing discriminator, the
///    high-confidence directly-related test of any graded (non-strong)
///    oracle strength that the repair targets with a new test beside it.
///
/// The first failing gate in this fixed order is the typed reason.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct RepairReadiness {
    pub(crate) ready: bool,
    pub(crate) fix_site: Option<RepairFixSite>,
    /// First failing gate (`not_candidate_actionable`, `missing_discriminator`,
    /// `discriminator_not_populated_for_language`, `static_limitation`,
    /// `fix_site_not_established`, `fix_site_not_test_surface`); `None` only
    /// when every gate is established.
    pub(crate) ineligibility: Option<&'static str>,
    /// The shared repair validator's own explanation when the seam-level
    /// admission refused an otherwise finding-ready item (#8717).
    pub(crate) seam_detail: Option<String>,
    /// The inline test target whose uncommitted changes hold the seam's repair
    /// start (typed, from the shared held-target predicate); set only with
    /// `seam_gate_refused`, never parsed from `seam_detail`.
    pub(crate) held_file: Option<String>,
    /// The producer-owned new-test proposal the seam's repair follows
    /// (#13204): the shared projection. When it also takes a fix-site shape
    /// (#13538) it is the item's fix site and the item is ready.
    pub(crate) proposed_new_test: Option<crate::analysis::new_test_target::SelectedProposal>,
}

impl RepairReadiness {
    /// Conjoin the shared seam-level repair validator's verdict (#8717).
    /// The validator that backs `ripr repair` is the one authority for why a
    /// seam is refused, so its refusal outranks every finding-level gate
    /// (#10718): the same item must carry the same typed cause here as in
    /// `ripr repair`, never a producer-side `fix_site_not_established` for an
    /// already-gripped, route-not-ready or seamless item. A finding-ready
    /// item becomes not ready, keeping no fix site, when that validator does
    /// not admit its seam. The one exception is a saved-worktree snapshot's
    /// withheld verdict (#7357): it is a snapshot-level fact, not a seam
    /// decision, so a finding-level gate stays the first failing gate there.
    pub(crate) fn with_seam_verdict(mut self, verdict: Option<&SeamVerdict>) -> Self {
        if let Some(SeamVerdict::Refused { code, detail }) = verdict
            && (self.ready || *code != crate::mcp::repair_admission::SEAM_WORKTREE_SOURCE)
        {
            self.ready = false;
            self.fix_site = None;
            self.ineligibility = Some(*code);
            self.seam_detail = Some(detail.clone());
            self.held_file = None;
        }
        if let Some(SeamVerdict::Held { file, detail }) = verdict {
            self.ready = false;
            self.fix_site = None;
            self.ineligibility = Some(crate::mcp::repair_admission::SEAM_GATE_REFUSED);
            self.seam_detail = Some(detail.clone());
            self.held_file = Some(file.clone());
        }
        // A fix site on the seam's own production file is not a test surface,
        // but the shared validator admitted that seam with its one governed
        // inline test module as the edit target (#5210). Promote only when
        // that module's file is exactly the fix site the finding named, so
        // the confinement stated here is the one the cage enforces; any
        // other combination stays refused.
        if let Some(SeamVerdict::AdmittedInline { file, module }) = verdict
            && self.ineligibility == Some("fix_site_not_test_surface")
            && let Some(site) = self.fix_site.as_mut()
            && site.file == *file
        {
            site.inline_test_module = Some(module.clone());
            self.ready = true;
            self.ineligibility = None;
        }
        self
    }

    /// Adopts the producer-owned new-test proposal when the shared gate's
    /// verdict names one (#13204, #13538). The verdict is the one authority:
    /// `ripr agent repair --phase before` starts from that proposal exactly
    /// when `repair_packet_eligibility` selects it, so a finding that passed
    /// the finding-level actionability and discriminator gates but held only
    /// for lack of an existing fix site (`fix_site_not_established`, or an
    /// existing test off a test surface) is promoted, with the proposal as its
    /// fix site, which is the file the CLI edit cage allows
    /// (`selected_target.path`). A ready item takes the same proposal fix site
    /// so MCP never names a different file than the cage. An item held by any
    /// other gate is untouched and names no proposal, and a proposal that
    /// cannot take a fix-site shape (see [`RepairFixSite::from_proposal`])
    /// stays held.
    pub(crate) fn with_selected_proposal(mut self, verdict: Option<&SeamVerdict>) -> Self {
        let Some(SeamVerdict::AdmittedProposed(selected)) = verdict else {
            return self;
        };
        if !(self.ready
            || matches!(
                self.ineligibility,
                Some("fix_site_not_established" | "fix_site_not_test_surface")
            ))
        {
            return self;
        }
        self.proposed_new_test = Some(selected.clone());
        if let Some(site) = RepairFixSite::from_proposal(selected) {
            self.ready = true;
            self.fix_site = Some(site);
            self.ineligibility = None;
            self.seam_detail = None;
        } else if self.ready {
            // The shared gate's target is the proposal, but it cannot take a
            // fix-site shape: the existing-test fix site would name a file the
            // CLI cage does not allow, so hold the item instead.
            self.ready = false;
            self.fix_site = None;
            self.ineligibility = Some("fix_site_not_established");
            self.seam_detail = Some(format!(
                "the shared repair gate (`ripr repair`) targets the new-test proposal `{}`, which cannot be confined as a fix site here, so no matching fix site is established",
                selected.file
            ));
        }
        self
    }

    /// Pin the fix site to the test the shared repair gate recommends
    /// (`ripr repair`'s "test to extend"), so MCP never names a different edit
    /// file than the CLI when several related tests qualify. The finding's
    /// candidates are searched for the recommended file; none matching is a
    /// fail-closed refusal naming that file rather than an alternative target.
    pub(crate) fn with_recommended_target(
        mut self,
        finding: &Finding,
        root: &Path,
        verdict: Option<&SeamVerdict>,
    ) -> Self {
        let Some(SeamVerdict::AdmittedExisting { file: recommended }) = verdict else {
            return self;
        };
        let Some(site) = self.fix_site.as_ref() else {
            return self;
        };
        if !self.ready || site.inline_test_module.is_some() {
            return self;
        }
        let named_missing = !finding.activation.missing_discriminators.is_empty()
            || finding
                .missing
                .iter()
                .any(|entry| entry.starts_with(crate::domain::MISSING_DISCRIMINATOR_VALUE_PREFIX));
        let named_missing_is_repair_target =
            named_missing && finding.class == crate::domain::ExposureClass::WeaklyExposed;
        let same_file = |candidate: &str| {
            candidate == recommended
                || crate::output::path::repository_relative_path_text(root, Path::new(candidate))
                    == crate::output::path::repository_relative_path_text(
                        root,
                        Path::new(recommended),
                    )
        };
        let matching = fix_site_candidates(finding, root, named_missing_is_repair_target)
            .into_iter()
            .find(|candidate| same_file(&candidate.file));
        match matching {
            // The pinned candidate meets every per-candidate `from_finding`
            // condition (strength and relation confidence are applied by
            // `fix_site_candidates`); the test-surface predicate is re-applied
            // here so swapping candidates can never widen the edit surface.
            Some(candidate) if !fix_site_is_test_surface(root, &candidate.file) => {
                self.ready = false;
                self.fix_site = Some(candidate);
                self.ineligibility = Some("fix_site_not_test_surface");
            }
            Some(candidate) => self.fix_site = Some(candidate),
            None => {
                self.ready = false;
                self.fix_site = None;
                self.ineligibility = Some("fix_site_not_established");
                self.seam_detail = Some(format!(
                    "the shared repair gate (`ripr repair`) names `{recommended}` as the test to extend, which is not among this item's high-confidence directly-related tests, so no matching fix site is established"
                ));
            }
        }
        self
    }

    /// The human sentence for this readiness: the shared validator's own
    /// explanation when it refused, else the finding-level gate sentence.
    pub(crate) fn detail(&self) -> String {
        match &self.seam_detail {
            Some(detail) => detail.clone(),
            None => self.reason().to_string(),
        }
    }

    pub(crate) fn from_finding(finding: &Finding, root: &Path) -> Self {
        if !finding.is_candidate_actionable() {
            return Self {
                ready: false,
                fix_site: None,
                ineligibility: Some("not_candidate_actionable"),
                seam_detail: None,
                held_file: None,
                proposed_new_test: None,
            };
        }
        let producer_named_missing_discriminator =
            !finding.activation.missing_discriminators.is_empty()
                || finding.missing.iter().any(|entry| {
                    entry.starts_with(crate::domain::MISSING_DISCRIMINATOR_VALUE_PREFIX)
                });
        // A named missing discriminator on a weakly exposed finding is the
        // repair target itself (#8717): the existing test reaches the changed
        // behavior without pinning the named value, and `ripr repair` extends
        // that test. It stays a refusal for every other class, where the
        // missing value does not describe a weak-test repair. Whether the
        // item is actually startable remains the shared seam validator's
        // decision, conjoined after these finding-level gates.
        let named_missing_is_repair_target = producer_named_missing_discriminator
            && finding.class == crate::domain::ExposureClass::WeaklyExposed;
        if producer_named_missing_discriminator && !named_missing_is_repair_target {
            return Self {
                ready: false,
                fix_site: None,
                ineligibility: Some("missing_discriminator"),
                seam_detail: None,
                held_file: None,
                proposed_new_test: None,
            };
        }
        let discriminator_unpopulated = finding
            .canonical_gap
            .as_ref()
            .is_none_or(|gap| gap.normalized_discriminator.trim().is_empty());
        if discriminator_unpopulated {
            // The refusal must name the actual producer condition: a finding
            // the producer withheld behind its own typed static limitation
            // (Python omits the canonical gap exactly then) refuses as
            // `static_limitation`; only a language producer that does not
            // populate canonical gaps at all refuses as
            // `discriminator_not_populated_for_language` (#5268).
            let ineligibility = if finding.static_limit_kind.is_some() {
                "static_limitation"
            } else {
                "discriminator_not_populated_for_language"
            };
            return Self {
                ready: false,
                fix_site: None,
                ineligibility: Some(ineligibility),
                seam_detail: None,
                held_file: None,
                proposed_new_test: None,
            };
        }
        // The gate contract is "a strong, high-confidence directly-related
        // test on a shared edit-cage test-surface path", so the path
        // predicate joins the search: a qualifying test-surface candidate
        // later in the list wins over a non-surface candidate earlier.
        //
        // The weak-test repair target (#8717) is extended, not replaced: the
        // test that reaches the changed behavior without pinning the named
        // value IS the fix site, exactly as `ripr repair` names it ("test to
        // extend"). Demanding a strong oracle there would contradict the
        // class (a strong direct test makes the item exposed) and refuse every
        // such item that the shared gate admits. A graded oracle is required;
        // an ungraded one cannot be extended into a discriminator.
        let candidates = fix_site_candidates(finding, root, named_missing_is_repair_target);
        let Some(first) = candidates.first().cloned() else {
            return Self {
                ready: false,
                fix_site: None,
                ineligibility: Some("fix_site_not_established"),
                seam_detail: None,
                held_file: None,
                proposed_new_test: None,
            };
        };
        let Some(fix_site) = candidates
            .into_iter()
            .find(|site| fix_site_is_test_surface(root, &site.file))
        else {
            return Self {
                ready: false,
                fix_site: Some(first),
                ineligibility: Some("fix_site_not_test_surface"),
                seam_detail: None,
                held_file: None,
                proposed_new_test: None,
            };
        };
        Self {
            ready: true,
            fix_site: Some(fix_site),
            ineligibility: None,
            seam_detail: None,
            held_file: None,
            proposed_new_test: None,
        }
    }

    pub(crate) fn reason(&self) -> &'static str {
        match self.ineligibility {
            Some("not_candidate_actionable") => {
                "the producer did not establish the changed source as candidate-current, so no repair target is actionable"
            }
            Some("missing_discriminator") => {
                "the producer did not establish a discriminator for the changed behavior (no normalized discriminator, or a producer-named missing discriminator on a finding that is not weakly exposed)"
            }
            Some("discriminator_not_populated_for_language") => {
                "the producer named no missing discriminator but has not populated a normalized discriminator for this language's findings yet, so the discriminator gate cannot be established from available producer facts; repair stays unavailable until the language producer populates canonical gaps"
            }
            Some("static_limitation") => {
                "the producer withheld this finding's canonical gap behind a typed static limitation on the finding itself; the limitation, not the language, explains why no normalized discriminator is established"
            }
            Some("fix_site_not_established") => {
                "no strong, high-confidence directly-related test establishes an exact fix site (for a weakly exposed finding that names its missing discriminator, no high-confidence directly-related test with a graded oracle to target)"
            }
            Some("fix_site_not_test_surface") => {
                "the strongest established fix site is not a test-surface path, and the shared repair gate did not admit it as the seam's one governed inline `#[cfg(test)]` module; only test-surface paths or that admitted module can be the authored edit target"
            }
            Some(
                crate::mcp::repair_admission::SEAM_ALREADY_GRIPPED
                | crate::mcp::repair_admission::SEAM_GATE_REFUSED
                | crate::mcp::repair_admission::SEAM_AMBIGUOUS
                | crate::mcp::repair_admission::SEAM_NOT_FOUND
                | crate::mcp::repair_admission::SEAM_INVENTORY_TRUNCATED
                | crate::mcp::repair_admission::SEAM_WORKTREE_SOURCE,
            ) => {
                "the shared seam-level repair validator behind `ripr repair` does not admit this item"
            }
            Some(_other) => "the producer did not establish every repair-readiness fact",
            None if self
                .fix_site
                .as_ref()
                .is_some_and(|site| site.new_test_kind.is_some()) =>
            {
                "every evaluated producer fact is established: candidate-current source, an established discriminator, and a producer-owned new-test proposal that the shared repair gate admitted as the seam's one repair target; no existing test is extended"
            }
            None if self
                .fix_site
                .as_ref()
                .is_some_and(|site| site.oracle_strength != "strong") =>
            {
                "every evaluated producer fact is established: candidate-current source, an established discriminator, and a high-confidence directly-related test of weaker oracle strength that the repair targets by adding a new test beside it, leaving that test unchanged, to pin the named missing discriminator"
            }
            None if self
                .fix_site
                .as_ref()
                .is_some_and(|site| site.inline_test_module.is_some()) =>
            {
                "every evaluated producer fact is established: candidate-current source, an established discriminator, and a strong directly-related test fix site inside the seam's own governed inline `#[cfg(test)]` module, which the shared repair gate admitted"
            }
            None => {
                "every evaluated producer fact is established: candidate-current source, an established discriminator, and a strong directly-related test fix site on a test surface"
            }
        }
    }
}

/// Whether a fix site's file is a test surface. The site spells its file as
/// stable path text (`%` escaped as `%25`), while the manifest authority
/// compares native names, so `spec/discount%.rs` is decoded before it asks
/// (#15910). A name that is not UTF-8 is not admitted.
fn fix_site_is_test_surface(root: &Path, file: &str) -> bool {
    crate::analysis::decode_stable_path_text(file)
        .to_str()
        .is_some_and(|native| crate::analysis::is_test_surface(root, native))
}

/// High-confidence directly-related tests that can be the fix site, strongest
/// oracle first (stable within a strength, so first-match among equals). A
/// weakly exposed finding that names its missing discriminator also accepts
/// the graded weaker oracles it extends (see `from_finding`).
fn fix_site_candidates(
    finding: &Finding,
    root: &Path,
    named_missing_is_repair_target: bool,
) -> Vec<RepairFixSite> {
    use crate::domain::OracleStrength;
    let rank = |strength: &OracleStrength| match strength {
        OracleStrength::Strong => Some(0),
        OracleStrength::Medium if named_missing_is_repair_target => Some(1),
        OracleStrength::Weak if named_missing_is_repair_target => Some(2),
        OracleStrength::Smoke if named_missing_is_repair_target => Some(3),
        _ => None,
    };
    let mut ranked = finding
        .related_tests
        .iter()
        .filter(|test| test.relation_confidence == Some(crate::domain::RelationConfidence::High))
        .filter_map(|test| rank(&test.oracle_strength).map(|rank| (rank, test)))
        .collect::<Vec<_>>();
    ranked.sort_by_key(|(rank, _)| *rank);
    ranked
        .into_iter()
        .map(|(_, test)| RepairFixSite {
            test_name: test.name.clone(),
            file: crate::output::path::repository_relative_path_text(root, &test.file),
            line: test.line,
            oracle: test.oracle.clone(),
            oracle_kind: test.oracle_kind.as_str(),
            oracle_strength: test.oracle_strength.as_str(),
            inline_test_module: None,
            new_test_kind: None,
        })
        .collect()
}

pub(crate) struct GapItem {
    pub(crate) canonical_id: String,
    pub(crate) finding_id: String,
    /// How many served items carry this `canonical_id` (#20431); 1 unless
    /// [`mark_shared_ids`] counted siblings. See [`Self::address`].
    group_size: usize,
    pub(crate) file: String,
    /// Exposure class wire token (`exposed`, `weakly_exposed`, ...) captured
    /// at projection time, so list filters re-read stored facts (#7464).
    pub(super) class: String,
    /// Language wire string (`rust`, `python`, ...) or `None` when the
    /// producer populated no language; stored for the same filter route.
    language: Option<String>,
    /// Small deterministic document used by `ripr_list_gaps`; its serialized
    /// byte length is the item's budget payload bytes. It projects stored
    /// class/language facts and the source line alongside the evidence core.
    /// The summary also carries the commit-time repair-readiness projection
    /// (`repair_packet_ready` plus the typed first-failing-gate
    /// `repair_ineligibility`, null when ready), so agents can sort
    /// actionable items without one `ripr_get_gap` call per candidate
    /// (#7464).
    pub(crate) list_summary: Value,
    list_summary_bytes: usize,
    /// The `ripr agent stub --at FILE:LINE --kind FAMILY` location the shared
    /// stub resolver (`stub_route_location`, the owner `ripr check` and
    /// `ripr repair` use) names for this finding, if any. A refused
    /// `ripr_prepare_repair` carries it in `next` for `seam_not_found` and
    /// `seam_ambiguous` (#11622); it is not part of any served document.
    pub(crate) stub_route: Option<(String, usize, &'static str)>,
    /// The changed seam's id when `--at` on `stub_route`'s line would refuse as
    /// ambiguous; the refusal's stub command then names `--seam-id` instead.
    /// An ambiguous line with no single validated seam has no `stub_route`.
    pub(crate) stub_seam_id: Option<String>,
    /// The finding's line when `stub_route` names another line's gap; the
    /// refusal then says so, as `ripr agent stub`'s `at_target` does.
    pub(crate) stub_requested_line: Option<usize>,
    /// The old condition `ripr check` would name with `--was` on the same stub
    /// route (#22115).
    pub(crate) stub_route_was: Option<String>,
    /// Complete bounded evidence document (without the per-request snapshot
    /// binding and links, which are injected at serve time). The repair
    /// projection reads `changed_behavior` and the discriminator from it.
    pub(crate) evidence_core: Value,
    /// `evidence_core` with no display caps, kept only when a cap cut
    /// something; `ripr_get_gap` serves it by digest (#1899).
    uncut_core: Option<Value>,
    pub(crate) evidence_bytes: usize,
    /// Producer candidate-actionability captured at projection time; the
    /// shared budget maps it to eligibility so MCP never invents its own.
    candidate_actionable: bool,
    /// Deterministic digest of `evidence_core`, bound into the snapshot
    /// identity so an evidence change yields a new snapshot id instead of
    /// serving altered bytes under the old identity.
    pub(crate) evidence_sha256: String,
    /// Producer-fact repair readiness projected at commit time; the evidence
    /// core embeds it so the snapshot identity binds readiness changes too.
    pub(crate) repair_readiness: RepairReadiness,
    /// The producer's own typed static limitation on the finding, captured at
    /// projection time so the limitation read re-uses the one vocabulary
    /// (`describe`/`next_step`) instead of re-deriving it.
    static_limit: Option<crate::domain::StaticLimitKind>,
    /// `Finding::is_proof_harness_only` captured at commit time (#12921).
    proof_harness_only: bool,
    /// The producer limit's reason as the CLI and LSP surfaces word it for this
    /// finding's probe family (`describe_for_family`), so the MCP reason cannot
    /// drift from them (#11821).
    static_limit_reason: Option<String>,
    /// The producer limit's next step when the finding's missing lines record
    /// a Python cause the human section also reads (`python_static_limit_guidance`,
    /// #19934); otherwise the kind's own language step applies.
    static_limit_specific_recovery: Option<&'static str>,
    /// Whether the finding's probe family is `predicate`, captured for the
    /// terminal-static-limit marker (#11622).
    predicate_family: bool,
}

/// The wire token of a producer static limit, shared by the limitation
/// document and the terminal-static-limit marker so they cannot disagree.
fn static_limit_token(kind: crate::domain::StaticLimitKind) -> String {
    serde_json::to_value(kind)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_else(|| "static_limitation".to_string())
}

/// The wire shape of the shared proposal projection on a gap item: snake_case
/// kind, file, the inline module only when one exists, and a plain statement.
pub(crate) fn proposed_new_test_json(
    selected: &crate::analysis::new_test_target::SelectedProposal,
) -> serde_json::Value {
    let mut value = json!({
        "kind": selected.kind,
        "file": selected.file,
        "summary": selected.statement(),
    });
    if let Some(module) = &selected.module {
        value["module"] = json!(module);
    }
    value
}

/// The canonical item identity a finding projects to: its canonical gap id
/// when the producer assigned one, else the finding id. One owner for the
/// served item and the owner opt-out withheld record (#14138), so a withheld
/// id refuses under the same spelling a served item would have carried.
pub(crate) fn canonical_id_of(finding: &Finding) -> String {
    finding
        .canonical_gap
        .as_ref()
        .map(|gap| gap.id.clone())
        .unwrap_or_else(|| finding.id.clone())
}

impl GapItem {
    /// `root` is the analyzed workspace root. Item locations use the shared
    /// finding-location renderer with a bare workspace-relative spelling.
    /// Related tests and fix sites use the repository-relative renderer
    /// (#5254 item 6), which also tolerates verbatim/UNC/case spelling drift.
    #[cfg(test)]
    pub(crate) fn from_finding(finding: &Finding, root: &Path) -> Result<Self, String> {
        Self::from_finding_admitted(finding, root, &SeamAdmission::unevaluated(), None)
    }

    /// [`Self::from_finding`] with the shared seam-level repair validator's
    /// verdict conjoined into the readiness projection (#8717), so the
    /// list summary, the evidence document, the snapshot identity and
    /// `ripr_prepare_repair` all carry the one admission decision.
    pub(crate) fn from_finding_admitted(
        finding: &Finding,
        root: &Path,
        admission: &SeamAdmission,
        changed: Option<&crate::analysis_outcome::ChangedLineIndex>,
    ) -> Result<Self, String> {
        let canonical_id = canonical_id_of(finding);
        let file = crate::analysis::finding_location_text_bare(root, &finding.probe.location.file);
        let served_file =
            crate::analysis::finding_location_text_bare(root, &finding.probe.location.file);
        let class = finding.class.as_str().to_string();
        let language = finding
            .language
            .as_ref()
            .map(|language| language.as_str().to_string());
        let line = finding.probe.location.line;

        let repair_readiness = RepairReadiness::from_finding(finding, root)
            .with_seam_verdict(admission.verdict(&finding.id).as_ref())
            .with_recommended_target(finding, root, admission.verdict(&finding.id).as_ref())
            .with_selected_proposal(admission.verdict(&finding.id).as_ref());
        let mut list_summary = json!({
            "canonical_id": canonical_id,
            "class": class,
            "language": language,
            "file": served_file,
            "line": line,
            "repair_packet_ready": repair_readiness.ready,
            "repair_ineligibility": repair_readiness.ineligibility,
        });
        // Additive (#13204): present only when the shared gate's target is the
        // producer-owned new-test proposal; the same projection the repair
        // card and packet read.
        if let Some(selected) = &repair_readiness.proposed_new_test {
            list_summary["proposed_new_test"] = proposed_new_test_json(selected);
        }
        // Additive (#12921): present only for a `no_static_path` item reached
        // solely by a proof harness ripr does not evaluate. It is a disclosure,
        // never test coverage; the class above is unchanged.
        if finding.is_proof_harness_only() {
            list_summary["proof_harness_only"] = json!(true);
        }
        let list_summary_bytes = serialized_bytes(&list_summary)?;

        // Only the stub-routed refusals print a stub command, so only they pay
        // for the ambiguity probe. An ambiguous `--at` line names the
        // validated seam id, or drops the route when no single seam stubs.
        let stub_route = crate::app::test_stub::stub_route_location(finding, root);
        let mut stub_requested_line = None;
        let (stub_route, stub_seam_id, stub_route_was) = if stub_route.is_some()
            && matches!(
                repair_readiness.ineligibility,
                Some("seam_not_found" | "seam_ambiguous" | "seam_gate_refused")
            ) {
            let (choice, was) =
                crate::app::test_stub::stub_route_mcp_projection(root, finding, changed);
            match choice {
                crate::app::test_stub::StubRouteSeamChoice::Location => (stub_route, None, was),
                crate::app::test_stub::StubRouteSeamChoice::Line { line, kind } => {
                    stub_requested_line = stub_route.as_ref().map(|(_, at, _)| *at);
                    (stub_route.map(|(file, _, _)| (file, line, kind)), None, was)
                }
                crate::app::test_stub::StubRouteSeamChoice::SeamId(id) => {
                    (stub_route, Some(id), was)
                }
                crate::app::test_stub::StubRouteSeamChoice::Unrunnable => (None, None, None),
            }
        } else {
            (stub_route, None, None)
        };
        let mut evidence_core = capped_evidence_core(
            finding,
            &canonical_id,
            root,
            &repair_readiness,
            DisplayCaps::BOUNDED,
        )?;
        let cut = finding.activation.observed_values.len() > MAX_OBSERVED_VALUES
            || finding.related_tests.len() > MAX_RELATED_TESTS;
        let uncut_core = cut
            .then(|| {
                capped_evidence_core(
                    finding,
                    &canonical_id,
                    root,
                    &repair_readiness,
                    DisplayCaps::NONE,
                )
            })
            .transpose()?;
        if let (Some(core), Some(object)) = (&uncut_core, evidence_core.as_object_mut()) {
            object.insert(
                "full_record".to_string(),
                full_record::commit_marker(&core.to_string()),
            );
        }
        let (evidence_bytes, evidence_sha256) = serialized_evidence_identity(&evidence_core)?;
        Ok(Self {
            canonical_id,
            finding_id: finding.id.clone(),
            group_size: 1,
            file,
            class,
            language,
            list_summary,
            list_summary_bytes,
            stub_route,
            stub_seam_id,
            stub_requested_line,
            stub_route_was,
            evidence_core,
            uncut_core,
            evidence_bytes,
            candidate_actionable: finding.is_candidate_actionable(),
            evidence_sha256,
            repair_readiness,
            predicate_family: finding.probe.family == crate::domain::ProbeFamily::Predicate,
            static_limit: finding.static_limit_kind,
            proof_harness_only: finding.is_proof_harness_only(),
            static_limit_reason: finding.static_limit_kind.map(|kind| {
                crate::domain::python_static_limit_guidance(&finding.missing).map_or_else(
                    || kind.describe_for_family(&finding.probe.family).into_owned(),
                    |(cause, _)| cause.to_string(),
                )
            }),
            static_limit_specific_recovery: finding
                .static_limit_kind
                .and_then(|_| crate::domain::python_static_limit_guidance(&finding.missing))
                .map(|(_, next)| next),
        })
    }

    /// The id that reads exactly this item (#20431): `canonical_id` unless
    /// other served items share it (the same changed text twice in one
    /// owner), then the finding id. `canonical_id` itself keeps its meaning.
    pub(crate) fn address(&self) -> &str {
        if self.is_id_shared() {
            &self.finding_id
        } else {
            &self.canonical_id
        }
    }

    pub(crate) fn is_id_shared(&self) -> bool {
        self.group_size > 1
    }

    /// The changed line, as the list row and the item document report it.
    pub(crate) fn line(&self) -> u64 {
        self.list_summary["line"].as_u64().unwrap_or_default()
    }

    pub(crate) fn class(&self) -> &str {
        &self.class
    }

    /// The gap is closed: an `exposed` item the shared seam gate refused as
    /// `seam_already_gripped` (existing tests already check the seam). The one
    /// predicate behind the default list exclusion and every "nothing to do"
    /// wording.
    pub(crate) fn is_closed_gap(&self) -> bool {
        self.class == crate::domain::ExposureClass::Exposed.as_str()
            && self.repair_readiness.ineligibility
                == Some(crate::mcp::repair_admission::SEAM_ALREADY_GRIPPED)
    }

    /// Whether this item is reached only by a proof harness ripr does not
    /// evaluate (#12921); the same fact as `Finding::is_proof_harness_only`.
    pub(crate) fn is_proof_harness_only(&self) -> bool {
        self.proof_harness_only
    }

    /// The recovery step for `kind` in this item's language (#17693).
    fn static_limit_recovery(&self, kind: crate::domain::StaticLimitKind) -> &'static str {
        self.static_limit_specific_recovery
            .unwrap_or_else(|| kind.next_step_for_language(self.language_id()))
    }

    fn language_id(&self) -> Option<crate::domain::LanguageId> {
        self.language
            .as_deref()
            .and_then(crate::domain::LanguageId::from_wire)
    }

    /// The producer's typed static limit when this is an `infection_unknown`
    /// predicate item (#11622): ripr named a static limit on the finding
    /// itself, so neither a refresh on unchanged input nor ripr's repair
    /// route changes it. Read from committed facts only; it adds no verdict.
    pub(crate) fn terminal_static_limit(&self) -> Option<Value> {
        if !(self.predicate_family && self.class == "infection_unknown") {
            return None;
        }
        let kind = self.static_limit?;
        Some(json!({
            "kind": static_limit_token(kind),
            "reason": self
                .static_limit_reason
                .clone()
                .unwrap_or_else(|| kind.describe().to_string()),
            "recovery": self.static_limit_recovery(kind),
        }))
    }

    /// The earliest producer fact that prevents a safe repair route for this
    /// item, read from facts committed with the snapshot: no analysis reruns
    /// and no limitation is invented here. Order is upstream first:
    ///
    /// 1. the producer's own typed static limitation on the finding
    ///    (`producer_static_limit`), which outranks every readiness gate
    ///    because it owns why no discriminator or fix site is establishable;
    /// 2. the first failing repair-readiness gate, attributed to the shared
    ///    seam validator (`seam_admission`) or to the finding-level gates
    ///    (`repair_readiness`);
    /// 3. otherwise `no_limitation_established`, an explicit typed answer
    ///    (never `null`) that claims no runtime or sufficiency result.
    pub(crate) fn limitation_document(&self, snapshot_id: &str) -> Value {
        let links = json!({
            "snapshot": format!("ripr://snapshot/{snapshot_id}"),
            "gap": format!("ripr://gap/{}", self.address()),
            "limitation": format!("ripr://gap/{}/limitation", self.address()),
        });
        let restart = json!({
            "snapshot_id": snapshot_id,
            "canonical_id": self.address(),
            "route": "ripr_refresh",
        });
        let guidance = finding_guidance(self);
        let advisory_next_step = guidance
            .get("recommended_next_step")
            .and_then(Value::as_str);
        let refresh_recovery =
            "call ripr_refresh and re-read this limitation against the new snapshot";
        let limitation = if let Some(kind) = self.static_limit {
            let kind_token = static_limit_token(kind);
            json!({
                "kind": kind_token,
                "stage": "producer_static_limit",
                "reason": self
                    .static_limit_reason
                    .clone()
                    .unwrap_or_else(|| kind.describe().to_string()),
                "recovery": self.static_limit_recovery(kind),
                "retryable": false,
                "prohibited_claim": "any exposure verdict or repair route stronger than the producer's typed static limitation: no `exposed` grip, no repair-ready item, and no runtime outcome is claimed",
                "restart": restart,
            })
        } else if let Some(code) = self.repair_readiness.ineligibility {
            let seam_owned = self.repair_readiness.seam_detail.is_some();
            // A custody refusal can describe either source. Its retained
            // detail already carries the source- and cause-specific remedy
            // from the custody owner; the shared code alone cannot choose a
            // refresh source without sending a dirty committed snapshot back
            // through the same refusal.
            let retryable = code == crate::mcp::repair_admission::SEAM_WORKTREE_SOURCE;
            let recovery = if retryable {
                format!(
                    "{}; keep the snapshot's explicit `base`, if any, in the refresh request, then re-read this limitation against the new snapshot",
                    self.repair_readiness.detail()
                )
            } else if self.is_closed_gap() {
                // The gap is closed: the same decision `ripr_prepare_repair`
                // words as `nothing_to_do`. "Make the test change it implies"
                // would contradict it.
                "nothing to do: existing tests already grip this seam, so the change is already pinned; refresh only after further edits".to_string()
            } else if let Some(step) = advisory_next_step {
                format!("{step}; then {refresh_recovery}")
            } else {
                format!(
                    "read the item's evidence with ripr_get_gap, make the test change it implies, then {refresh_recovery}"
                )
            };
            json!({
                "kind": code,
                "stage": if seam_owned { "seam_admission" } else { "repair_readiness" },
                "reason": self.repair_readiness.detail(),
                "recovery": recovery,
                "retryable": retryable,
                "prohibited_claim": "repair readiness: this item is not repair-ready, so no repair transaction or authored edit is established from it",
                "restart": restart,
            })
        } else {
            json!({
                "kind": LIMITATION_NONE_ESTABLISHED,
                "stage": "none",
                "reason": "no producer limitation is committed for this item: its static limitation is unset and every repair-readiness gate is established",
                "recovery": "none required; read ripr_get_repair_card for the repair route",
                "retryable": false,
                "prohibited_claim": "runtime or sufficiency outcome: an absent static limitation is not a mutation result, a passing test, or proof that a repair is correct",
                "restart": restart,
            })
        };
        json!({
            "schema_version": LIMITATION_SCHEMA_VERSION,
            "snapshot_id": snapshot_id,
            "canonical_id": self.canonical_id,
            "class": self.class,
            "limitation": limitation,
            "links": links,
            "claim_boundary": "The earliest committed producer limitation for one canonical item. Static analysis only: this document does not edit source, execute tests or mutation, or authorize a repair transaction.",
            "limitations": [
                "reads facts committed with the completed snapshot; it never reruns analysis",
                "a missing or limited fact is reported as a typed limitation and never becomes a stronger route",
            ],
        })
    }

    pub(crate) fn language(&self) -> Option<&str> {
        self.language.as_deref()
    }

    /// Commit-time repair readiness: `true` only when every producer gate
    /// was established. Matches the `readiness.repair_packet_ready` fact the
    /// same item's `ripr_get_gap` document reports (#7464).
    pub(crate) fn repair_ready(&self) -> bool {
        self.repair_readiness.ready
    }

    pub(crate) fn list_summary_bytes(&self) -> usize {
        self.list_summary_bytes
    }

    /// The complete record of a cut item: compact JSON of the item with no
    /// display caps, without the per-request `links`. `source_currentness` is
    /// the value this read serves, which may be weaker than the committed one.
    pub(crate) fn full_record(&self, source_currentness: Option<&Value>) -> Option<String> {
        let mut core = self.uncut_core.clone()?;
        if let (Some(value), Some(object)) = (source_currentness, core.as_object_mut()) {
            object.insert("source_currentness".to_string(), value.clone());
        }
        Some(core.to_string())
    }

    /// The complete item document for one committed snapshot. The caller
    /// binds the snapshot identity and the resource links; a missing repair
    /// link stays an explicit `null`, never prose invention.
    pub(crate) fn document(&self, snapshot_id: &str) -> Value {
        json!({
            "schema_version": GAP_SCHEMA_VERSION,
            "snapshot_id": snapshot_id,
            "item": serde_json::Value::Object({
                let mut object = self
                    .evidence_core
                    .as_object()
                    .cloned()
                    .unwrap_or_default();
                object.insert(
                    "links".to_string(),
                    json!({
                        "snapshot": format!("ripr://snapshot/{snapshot_id}"),
                        "gap": format!("ripr://gap/{}", self.address()),
                        "repair_attempt": Value::Null,
                        "repair_attempt_note": "ripr://repair-attempt/{attempt_id} binds once ripr_prepare_repair creates the session transaction for this item",
                    }),
                );
                object
            }),
            "claim_boundary": "Static exposure evidence for one canonical item. This document does not edit source, execute tests or mutation, or authorize a repair transaction.",
            "limitations": [
                "evidence is static analysis only; no runtime, mutation, or test-execution result is claimed",
                "missing or limited fields remain typed limitations and never become repair-ready",
            ],
        })
    }
}

/// Most `observed_values` entries one gap document carries.
pub(crate) const MAX_OBSERVED_VALUES: usize = 12;
/// A value fact counts as near a related test when its line falls within this
/// many lines after the test's start line.
const RELATED_TEST_VALUE_WINDOW: usize = 40;

#[cfg(test)]
fn bounded_activation(
    activation: &crate::domain::ActivationEvidence,
    related_tests: &[crate::domain::RelatedTest],
) -> Result<Value, String> {
    capped_activation(activation, related_tests, MAX_OBSERVED_VALUES)
}

/// The activation block with `observed_values` bounded. The producer lists
/// every literal it saw across the test surface, which for a heavily tested
/// file is ~10 KB of values from unrelated tests (agent-experience MCP audit
/// finding 3). Entries on or just after a related test's line come first,
/// the rest follow in producer order, the list is capped, and the omission is
/// disclosed with a total and an omitted count; no entry is rewritten and
/// `missing_discriminators` is untouched.
fn capped_activation(
    activation: &crate::domain::ActivationEvidence,
    related_tests: &[crate::domain::RelatedTest],
    cap: usize,
) -> Result<Value, String> {
    let mut value = serde_json::to_value(activation)
        .map_err(|error| format!("serialize activation evidence: {error}"))?;
    let total = activation.observed_values.len();
    let near_related = |line: usize| {
        related_tests
            .iter()
            .any(|test| line >= test.line && line - test.line <= RELATED_TEST_VALUE_WINDOW)
    };
    let mut ranked: Vec<&crate::domain::ValueFact> = activation
        .observed_values
        .iter()
        .filter(|fact| near_related(fact.line))
        .collect();
    ranked.extend(
        activation
            .observed_values
            .iter()
            .filter(|fact| !near_related(fact.line)),
    );
    ranked.truncate(cap);
    let kept = ranked.len();
    if let Some(object) = value.as_object_mut() {
        object.insert(
            "observed_values".to_string(),
            serde_json::to_value(&ranked)
                .map_err(|error| format!("serialize observed values: {error}"))?,
        );
        object.insert("observed_values_total".to_string(), json!(total));
        object.insert(
            "observed_values_omitted".to_string(),
            json!(total.saturating_sub(kept)),
        );
    }
    Ok(value)
}

/// Most related-test rows one gap document carries, in producer order; the
/// same per-finding cap as the check JSON (`MAX_RELATED_TESTS_PER_FINDING_JSON`).
/// `related_tests_total` keeps the full count, so the omission stays disclosed.
pub(crate) const MAX_RELATED_TESTS: usize = crate::output::related_test_window::MAX_RELATED_TESTS;

/// The producer's `evidence` lines without the per-test lines of related tests
/// this document does not retain, and how many lines were dropped. A Python
/// finding writes several lines per candidate test, each ending in
/// ` (<test name>)`; on a heavily tested owner (113 tests in python-slugify)
/// that alone is ~53 KB and pushed one gap past the MCP response bound, so
/// `ripr_get_gap` could not return it at all. A line is dropped only when its
/// trailing parenthesized name is an omitted row's name that no retained row
/// shares; every other line, and the order, is kept as produced. Display
/// bounding only: no class, readiness or credit reads this projection.
fn bounded_evidence(
    evidence: &[String],
    related_tests: &[crate::domain::RelatedTest],
    retained: usize,
) -> (Vec<String>, usize) {
    let rows = related_tests.iter().take(retained).collect::<Vec<_>>();
    crate::output::related_test_window::bounded_evidence(evidence, related_tests, &rows)
}

/// The evidence lines with a nested package's verify command spelled as it
/// runs from the server root (#20433). The TypeScript and Python producers
/// write the command relative to the package and name the directory on another
/// line; `ripr check` prints the two joined, and an agent that runs the bare
/// line from the server root finds no such test file. A root-level command and
/// every other line are kept as produced.
fn runnable_evidence(finding: &Finding, evidence: Vec<String>) -> Vec<String> {
    const TYPESCRIPT: &str = "typescript_verify_command: ";
    const PYTHON: &str = "suggested_verify_command: ";
    let typescript_cwd =
        crate::output::typescript_preview_card::typescript_nested_verify_cwd(finding);
    let python_cwd = crate::output::python_repair_card::python_nested_verify_cwd(finding);
    evidence
        .into_iter()
        .map(|line| {
            for (prefix, cwd) in [(TYPESCRIPT, &typescript_cwd), (PYTHON, &python_cwd)] {
                if let (Some(command), Some(dir)) = (line.strip_prefix(prefix), cwd) {
                    let rooted = crate::output::python_repair_card::rooted_verify_display(
                        Some(dir),
                        command,
                    );
                    return format!("{prefix}{rooted}");
                }
            }
            line
        })
        .collect()
}

#[cfg(test)]
fn gap_evidence_core(
    finding: &Finding,
    canonical_id: &str,
    root: &Path,
    readiness: &RepairReadiness,
) -> Result<Value, String> {
    capped_evidence_core(finding, canonical_id, root, readiness, DisplayCaps::BOUNDED)
}

/// The display caps one evidence projection applies.
#[derive(Clone, Copy)]
struct DisplayCaps {
    observed_values: usize,
    related_tests: usize,
}

impl DisplayCaps {
    const BOUNDED: Self = Self {
        observed_values: MAX_OBSERVED_VALUES,
        related_tests: MAX_RELATED_TESTS,
    };
    const NONE: Self = Self {
        observed_values: usize::MAX,
        related_tests: usize::MAX,
    };
}

/// Producer-owned evidence fields, projected once per finding and cap set. Fields the
/// producer does not populate stay typed `null`/`absent` states in the
/// serialized finding values rather than being back-filled here.
fn capped_evidence_core(
    finding: &Finding,
    canonical_id: &str,
    root: &Path,
    readiness: &RepairReadiness,
    caps: DisplayCaps,
) -> Result<Value, String> {
    let activation = capped_activation(
        &finding.activation,
        &finding.related_tests,
        caps.observed_values,
    )?;
    let retained_tests = finding.related_tests.len().min(caps.related_tests);
    let (evidence, evidence_omitted) =
        bounded_evidence(&finding.evidence, &finding.related_tests, retained_tests);
    let evidence = runnable_evidence(finding, evidence);
    let related_tests = finding
        .related_tests
        .iter()
        .take(retained_tests)
        .map(|test| {
            json!({
                "name": test.name,
                "file": crate::output::path::repository_relative_path_text(root, &test.file),
                "line": test.line,
                "oracle": test.oracle,
                "oracle_kind": test.oracle_kind.as_str(),
                "oracle_strength": test.oracle_strength.as_str(),
                "relation_reason": test.relation_reason.map(|reason| reason.as_str()),
                "relation_confidence": test.relation_confidence.map(|confidence| confidence.as_str()),
                "miss": test.miss.map(|miss| miss.as_str()),
                "why": crate::output::related_test_miss::related_test_miss_reason(
                    test,
                    &finding.probe.family,
                ),
            })
        })
        .collect::<Vec<_>>();
    let mut changed_behavior = json!({
        "expression": finding.probe.expression,
        "before": finding.probe.before,
        "after": finding.probe.after,
        "delta_kind": finding.probe.delta.as_str(),
        "probe_family": finding.probe.family.as_str(),
        "expected_sinks": finding.probe.expected_sinks,
    });
    // #19768: a finding with no canonical gap (every TypeScript and Python
    // preview finding) has no `causal_attribution`, so name the function the
    // changed line belongs to here: the probe owner the agent format's
    // `owner=` line names (`path::` prefix dropped). Only those findings get
    // the key, so a gap with a canonical owner keeps its evidence bytes (and
    // its `evidence_sha256` and snapshot id), as does a probe with no owner.
    if let (None, Some(owner), Some(object)) = (
        finding.canonical_gap.as_ref(),
        finding
            .probe
            .owner
            .as_ref()
            .map(|owner| {
                owner
                    .0
                    .split_once("::")
                    .map_or(owner.0.as_str(), |(_, name)| name)
            })
            .filter(|name| !name.is_empty()),
        changed_behavior.as_object_mut(),
    ) {
        object.insert("owner".to_string(), Value::from(owner));
    }
    // #14420: a head-only match arm (`Size::Medium =>`) also names the result
    // the flow model read on its line (`450`), the value a test must pin.
    // Present only when read, so other gaps keep their bytes.
    if let (Some(result), Some(object)) = (
        crate::output::flow_sink_line::head_only_arm_result(finding),
        changed_behavior.as_object_mut(),
    ) {
        object.insert("arm_result".to_string(), Value::from(result));
    }
    // #15420: a predicate whose `before` is the whole old line also names
    // the old `if`/`while` condition, at the granularity of `after`. Present
    // only when read; `before` keeps the whole old line.
    if let (Some(condition), Some(object)) = (
        crate::analysis::old_condition_of_whole_line(finding),
        changed_behavior.as_object_mut(),
    ) {
        object.insert("before_condition".to_string(), Value::from(condition));
    }
    let source_currentness = serde_json::to_value(finding.source_currentness)
        .map_err(|error| format!("serialize source currentness: {error}"))?;
    let static_limitation = finding
        .static_limit_kind
        .as_ref()
        .map(serde_json::to_value)
        .transpose()
        .map_err(|error| format!("serialize static limitation: {error}"))?;
    let canonical_gap = finding
        .canonical_gap
        .as_ref()
        .map(|gap| {
            json!({
                "id": gap.id,
                "language": gap.language,
                "owner": gap.owner,
                "behavior_kind": gap.behavior_kind,
                "probe_kind": gap.probe_kind,
                "normalized_discriminator": gap.normalized_discriminator,
            })
        })
        .unwrap_or(Value::Null);

    let mut core = json!({
        "canonical_id": canonical_id,
        "finding_id": finding.id,
        "class": finding.class.as_str(),
        "language": finding.language.as_ref().map(|language| language.as_str()),
        "location": {
            "file": crate::analysis::finding_location_text_bare(root, &finding.probe.location.file),
            "line": finding.probe.location.line,
            "column": finding.probe.location.column,
        },
        "changed_behavior": changed_behavior,
        "causal_attribution": canonical_gap,
        "discriminator_availability": activation,
        "related_tests_total": finding.related_tests_total(),
        "related_tests": related_tests,
        "evidence": evidence,
        "evidence_omitted": evidence_omitted,
        "missing": finding.missing,
        "static_limitation": static_limitation,
        "source_currentness": source_currentness,
        "recommended_next_step": crate::output::next_step::unresolved_edge_guidance(finding)
            .or_else(|| finding.recommended_next_step.clone()),
        "readiness": {
            "repair_packet_ready": readiness.ready,
            "reason": readiness.detail(),
        },
        "repair_boundary": {
            "allowed_edit_surface": "none_declared",
            "must_not_change": "none_declared",
        },
    });
    // #15335: the old-file line of a finding on removed code. `location.line`
    // stays the current-file position; the key is present only when the
    // producer named exactly one removed line, as in check JSON.
    if let (Some(base_line), Some(object)) = (finding.base_line, core.as_object_mut()) {
        object.insert("base_line".to_string(), Value::from(base_line));
        // #18014: the old path, when the diff renamed the file.
        if let Some(base_file) = &finding.base_file {
            object.insert(
                "base_file".to_string(),
                Value::from(crate::analysis::stable_source_path_text(base_file)),
            );
        }
    }
    // #20438: a preview-language finding carries the grade `ripr check --format
    // json` reports for it, under the same names, so an agent never reads
    // advisory evidence as Rust-grade. Rust findings have no preview status and
    // keep their evidence bytes.
    if let (Some(status), Some(object)) = (finding.language_status, core.as_object_mut()) {
        object.insert("language_status".to_string(), Value::from(status.as_str()));
        // Two decimals, as the check JSON writes it.
        object.insert(
            "confidence".to_string(),
            json!((f64::from(finding.confidence) * 100.0).round() / 100.0),
        );
        if let Some(line) =
            crate::domain::why_capped_line(&finding.confidence_basis, finding.language)
        {
            object.insert("confidence_why_capped".to_string(), Value::from(line));
        }
    }
    Ok(core)
}

/// Most sibling addresses one shared-id gap read lists.
const SHARED_ID_MEMBERS_LIMIT: usize = 20;

/// #20431: count the items that share each `canonical_id` and give every
/// member of a shared group its address on the list row: `finding_id` plus
/// `canonical_gap_group_size` (the check JSON field name). Rows of an
/// unshared id keep their bytes. `items` is sorted by `canonical_id`.
pub(crate) fn mark_shared_ids(items: &mut [GapItem]) -> Result<(), String> {
    for group in items.chunk_by_mut(|left, right| left.canonical_id == right.canonical_id) {
        let size = group.len();
        if size < 2 {
            continue;
        }
        for item in group {
            item.group_size = size;
            item.list_summary["finding_id"] = json!(item.finding_id);
            item.list_summary["canonical_gap_group_size"] = json!(size);
            item.list_summary_bytes = serialized_bytes(&item.list_summary)?;
        }
    }
    Ok(())
}

/// The refusal a single-item tool other than `ripr_get_gap` returns for a
/// shared `canonical_id` (#20431): the member finding ids are the next step.
pub(crate) fn shared_id_refusal<'a>(
    first: &GapItem,
    members: impl Iterator<Item = &'a GapItem>,
) -> AttemptFailure {
    let members = members.take(SHARED_ID_MEMBERS_LIMIT).collect::<Vec<_>>();
    let listed = members
        .iter()
        .map(|item| format!("{} (line {})", item.finding_id, item.line()))
        .collect::<Vec<_>>()
        .join(", ");
    AttemptFailure::new(
        CODE_INVALID_ARGUMENT,
        format!(
            "canonical_id names {} items and this tool never picks one: {listed}",
            first.group_size
        ),
        "call again with one member's finding_id as canonical_id; ripr_get_gap reads each member",
    )
    .with_data(json!({
        "argument": "canonical_id",
        "canonical_id": first.canonical_id,
        "canonical_gap_group_size": first.group_size,
        "allowed": members.iter().map(|item| &item.finding_id).collect::<Vec<_>>(),
    }))
}

/// The disclosure a gap read by a shared `canonical_id` carries (#20431):
/// which member was served and how to read the others.
pub(crate) fn shared_id_disclosure<'a>(
    served: &GapItem,
    members: impl Iterator<Item = &'a GapItem>,
) -> Value {
    json!({
        "canonical_id": served.canonical_id,
        "canonical_gap_group_size": served.group_size,
        "served_finding_id": served.finding_id,
        "members": members
            .take(SHARED_ID_MEMBERS_LIMIT)
            .map(|item| json!({ "finding_id": item.finding_id, "line": item.line() }))
            .collect::<Vec<_>>(),
        "next": "this canonical_id names several items; pass a member's finding_id to ripr_get_gap to read that one",
    })
}

/// #11213: the finding's own `missing` and `recommended_next_step`, read from
/// the same committed `evidence_core` that `ripr_get_gap` serves, so a
/// not-ready repair card or `ripr_prepare_repair` refusal tells an agent what
/// to change without a second call. Additive and advisory: it carries no
/// readiness, never replaces the typed refusal, and invents nothing the gap
/// does not already hold.
pub(super) fn finding_guidance(item: &GapItem) -> Value {
    json!({
        "missing": item.evidence_core.get("missing").cloned().unwrap_or(Value::Null),
        "recommended_next_step": item
            .evidence_core
            .get("recommended_next_step")
            .cloned()
            .unwrap_or(Value::Null),
        "gap_route": {
            "tool": "ripr_get_gap",
            "arguments": { "canonical_id": item.address() },
        },
    })
}

/// Budget items for the shared [`crate::lsp::diagnostic_budget`] authority.
/// Eligibility is the producer's candidate-actionability predicate captured
/// at projection time; MCP does not invent its own filter or ranking. Every
/// item here is a gap from the analyzed change, so they share one unset
/// (128) selection key and the budget's canonical-id-then-document order is
/// the only ordering applied. (The LSP bridge ranks the same findings ahead
/// of repository seam inventory rows, which this list never carries.)
pub(crate) fn budget_items(
    items: &[GapItem],
) -> Vec<crate::lsp::diagnostic_budget::DiagnosticBudgetItem> {
    use crate::lsp::diagnostic_budget::{
        DiagnosticBudgetEligibility, DiagnosticBudgetItem, DiagnosticSelectionKey,
    };
    items
        .iter()
        .map(|item| DiagnosticBudgetItem {
            canonical_id: item.canonical_id.clone(),
            // Budget buckets keep the shared finding-location spelling.
            document: item.file.clone(),
            payload_bytes: item.list_summary_bytes(),
            inline_detail_bytes: item
                .evidence_bytes
                .saturating_sub(item.list_summary_bytes()),
            eligibility: if item.candidate_actionable {
                DiagnosticBudgetEligibility::Actionable
            } else {
                DiagnosticBudgetEligibility::ProfileFiltered
            },
            selection_key: DiagnosticSelectionKey {
                repair_route_rank: 128,
                causal_rank: 128,
                evidence_rank: 128,
            },
        })
        .collect()
}

/// Tolerate exactly one trailing slash on a captured resource id (#9895).
/// Clients — especially LLMs hand-assembling `ripr://` links — not
/// uncommonly produce `ripr://gap/{id}/`; every id-bearing resource route
/// normalizes that single slash instead of answering `item_not_found` for
/// an id that merely looks typo'd. Two trailing slashes still miss: the
/// second one is not a normalization artifact, it is a different (invalid)
/// id.
pub(crate) fn trim_one_trailing_slash(id: &str) -> &str {
    id.strip_suffix('/').unwrap_or(id)
}

/// Extract the canonical item id from a `ripr://gap/{id}` resource URI.
///
/// The producer gap id embeds a workspace-relative path (Python, and since
/// #5268 Rust), so the suffix is read whole: the `ripr://gap/` prefix alone
/// routes the URI, and only an empty suffix fails. One trailing slash is
/// normalized away (see [`trim_one_trailing_slash`]). Returns `None` for
/// any other URI, including the exact status resource.
pub(crate) fn gap_resource_id(uri: &str) -> Option<&str> {
    uri.strip_prefix("ripr://gap/")
        .map(trim_one_trailing_slash)
        // A residual trailing slash means the URI carried more than one —
        // that id does not exist, so the route misses rather than
        // normalizing a second slash away. Gap ids embed workspace-relative
        // paths, so only the trailing position is rejected.
        .filter(|id| !id.is_empty() && !id.ends_with('/'))
}

/// Suffix of the `ripr://gap/{canonical_id}/limitation` resource route.
const LIMITATION_RESOURCE_SUFFIX: &str = "/limitation";

/// Extract the canonical item id from a `ripr://gap/{id}/limitation` URI.
/// Canonical ids embed workspace-relative paths, so the id is the whole text
/// between the `ripr://gap/` prefix and the `/limitation` suffix. The caller
/// must still prefer the plain gap route when the full suffix is itself an
/// existing item id.
pub(crate) fn limitation_resource_id(uri: &str) -> Option<&str> {
    uri.strip_prefix("ripr://gap/")
        .map(trim_one_trailing_slash)
        .and_then(|rest| rest.strip_suffix(LIMITATION_RESOURCE_SUFFIX))
        .filter(|id| !id.is_empty() && !id.ends_with('/'))
}

/// Extract the snapshot id from a `ripr://snapshot/{id}` resource URI.
/// Simple URI-template expansion encodes the canonical id's colons. Decode
/// only the captured id, once, while retaining raw-id compatibility (#13229).
pub(crate) fn snapshot_resource_id(uri: &str) -> Option<Cow<'_, str>> {
    let captured = uri
        .strip_prefix("ripr://snapshot/")
        .map(trim_one_trailing_slash)
        .filter(|id| !id.is_empty() && !id.contains('/'))?;
    Some(
        percent_decode_resource_id(captured)
            .map(Cow::Owned)
            .unwrap_or(Cow::Borrowed(captured)),
    )
}

/// Percent-decode a captured resource-id segment (#8736). Canonical ids
/// embed workspace-relative file paths raw — spaces, `#`, and non-ASCII
/// characters are literal — while URI-emitting clients must percent-encode
/// those characters to form a valid URI. Each `%XX` with two hex digits
/// (either case) decodes to its byte; a stray `%` or a short tail stays
/// literal, so a capture that is already raw decodes to itself. Returns
/// `None` when nothing decoded or the decode is not UTF-8: the resource
/// route then keeps the raw capture and its ordinary miss mapping.
pub(crate) fn percent_decode_resource_id(segment: &str) -> Option<String> {
    if !segment.contains('%') {
        return None;
    }
    let bytes = segment.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    let mut changed = false;
    while index < bytes.len() {
        let rest = &bytes[index..];
        if rest[0] == b'%'
            && rest.len() >= 3
            && let (Some(high), Some(low)) = (hex_value(rest[1]), hex_value(rest[2]))
        {
            decoded.push(high * 16 + low);
            index += 3;
            changed = true;
        } else {
            decoded.push(rest[0]);
            index += 1;
        }
    }
    if !changed {
        return None;
    }
    String::from_utf8(decoded)
        .ok()
        .filter(|decoded| decoded != segment)
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn serialized_bytes(value: &Value) -> Result<usize, String> {
    struct LengthWriter(usize);

    impl std::io::Write for LengthWriter {
        fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
            self.0 += buffer.len();
            Ok(buffer.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let mut writer = LengthWriter(0);
    serde_json::to_writer(&mut writer, value)
        .map_err(|error| format!("serialize gap item: {error}"))?;
    Ok(writer.0)
}

/// Count and hash the same encoded evidence bytes without retaining them or
/// serializing twice. Snapshot identity binds the digest, so an evidence change
/// still produces a new identity even when its encoded length is unchanged.
fn serialized_evidence_identity(value: &impl serde::Serialize) -> Result<(usize, String), String> {
    struct IdentityWriter {
        bytes: usize,
        digest: Sha256,
    }

    impl std::io::Write for IdentityWriter {
        fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
            self.bytes += buffer.len();
            self.digest.update(buffer);
            Ok(buffer.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let mut writer = IdentityWriter {
        bytes: 0,
        digest: Sha256::new(),
    };
    // Preserve the first serialization failure's context from the previous
    // length pass. The same Value and infallible writer supplied both passes.
    serde_json::to_writer(&mut writer, value)
        .map_err(|error| format!("serialize gap item: {error}"))?;
    Ok((writer.bytes, format!("{:x}", writer.digest.finalize())))
}

/// One fully-established candidate finding shared by the `gaps` and `repair`
/// test suites: candidate-current source, a normalized discriminator, and one
/// strong, high-confidence directly-related test on a test surface.
#[cfg(test)]
pub(crate) fn test_finding() -> Result<Finding, String> {
    use crate::domain::{
        ActivationEvidence, Confidence, DeltaKind, Probe, ProbeFamily, ProbeId, RelatedTest,
        RiprEvidence, SourceLocation, StageEvidence, StageState,
    };
    let stage = || StageEvidence::new(StageState::Unknown, Confidence::Unknown, "test");
    Ok(Finding {
        analysis_scope: crate::domain::AnalysisScope::Diff,
        confidence_basis: Vec::new(),
        id: "finding:test:1".to_string(),
        canonical_gap: Some(crate::domain::FindingCanonicalGap {
            id: "gap:test:1".to_string(),
            language: "rust".to_string(),
            file: "src/lib.rs".to_string(),
            owner: "checkout".to_string(),
            behavior_kind: "predicate".to_string(),
            probe_kind: "predicate".to_string(),
            normalized_discriminator: "total == 10000".to_string(),
        }),
        probe: Probe {
            before_condition: None,
            id: ProbeId("probe:test:1".to_string()),
            location: SourceLocation::new("src/lib.rs", 12, 5),
            owner: Some(crate::domain::SymbolId("symbol:checkout".to_string())),
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Value,
            before: Some("total > 10000".to_string()),
            after: Some("total >= 10000".to_string()),
            expression: "total >= 10000".to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        },
        class: crate::domain::ExposureClass::WeaklyExposed,
        ripr: RiprEvidence {
            reach: stage(),
            infect: stage(),
            propagate: stage(),
            reveal: crate::domain::RevealEvidence {
                observe: stage(),
                discriminate: stage(),
            },
        },
        confidence: 0.5,
        evidence: vec!["the changed comparison reaches the checkout return".to_string()],
        missing: vec!["No strong discriminator was detected".to_string()],
        flow_sinks: Vec::new(),
        activation: ActivationEvidence::default(),
        stop_reasons: Vec::new(),
        related_tests_matched_total: Some(1),
        related_tests: vec![RelatedTest {
            name: "checkout_totals".to_string(),
            file: std::path::PathBuf::from("tests/checkout.rs"),
            line: 40,
            oracle: Some("assert_eq!(total, 10001)".to_string()),
            oracle_kind: crate::domain::OracleKind::ExactValue,
            oracle_strength: crate::domain::OracleStrength::Strong,
            relation_reason: Some(crate::domain::RelationReason::DirectOwnerCall),
            relation_confidence: Some(crate::domain::RelationConfidence::High),
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        }],
        recommended_next_step: Some("add a boundary assertion for 10000".to_string()),
        language: Some(crate::domain::LanguageId::Rust),
        language_status: None,
        owner_kind: None,
        static_limit_kind: None,
        changed_sink: Some("total".to_string()),
        observed_sink: None,
        oracle_alignment: None,
        alignment_reason: None,
        superseded_alignment_reason: None,
        source_currentness: crate::domain::SourceCurrentness::CandidateCurrent,
        base_line: None,
        base_file: None,
    })
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod stub_was_parity_tests;
