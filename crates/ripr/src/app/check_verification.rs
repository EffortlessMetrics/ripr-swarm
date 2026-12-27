//! The post-edit completion verdict for a check run (#13516).
//!
//! One owner for whether a [`CheckOutput`] establishes static completion:
//! renderers (the Agent `verify=` record) only format this typed result. It is
//! a pure projection of producer-owned facts: the closed analysis outcome, the
//! full summary counts (never a displayed or triaged subset) and the
//! working-tree, partial-scope and no-scope disclosures. It adds no classifier
//! decision of its own, and it is static evidence only.

mod tests_in_diff;

use super::CheckOutput;
use crate::analysis_outcome::AnalysisOutcomeKind;
use crate::domain::{ExposureClass, Finding, LanguageStatus, OracleStrength, SourceCurrentness};
use tests_in_diff::AddedTests;

/// Why a check run does not establish completion, in record order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum VerificationRefusal {
    /// The run carries no producer analysis outcome.
    OutcomeMissing,
    /// The outcome is complete but had no behavior in scope.
    NoBehaviorInScope,
    /// The outcome is partial, unsupported or failed.
    AnalysisIncomplete,
    /// Full summary findings exceed full summary exposed findings. Named for
    /// what it counts, not "gaps": a limited finding (`static_unknown`, ...)
    /// is not a test-side gap in the agent header, and the record must not
    /// contradict a `gaps=0` header (#13825).
    UnexposedFindingsRemain,
    /// A committed-history run left uncommitted source/test edits unanalyzed.
    UnanalyzedWorkingTree,
    /// Untracked source/test files in a language enabled for this run were
    /// excluded from the diff. Gitignored files never refuse: the repository
    /// excludes them on purpose and the human/GitHub/JSON notes keep naming
    /// them.
    UntrackedSourceExcluded,
    /// The run analyzed a bounded partition of the diff.
    PartialScope,
    /// The caller provided no analysis scope.
    NoScope,
}

impl VerificationRefusal {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::OutcomeMissing => "outcome_missing",
            Self::NoBehaviorInScope => "no_behavior_in_scope",
            Self::AnalysisIncomplete => "analysis_incomplete",
            Self::UnexposedFindingsRemain => "unexposed_findings_remain",
            Self::UnanalyzedWorkingTree => "unanalyzed_working_tree",
            Self::UntrackedSourceExcluded => "untracked_source_excluded",
            Self::PartialScope => "partial_scope",
            Self::NoScope => "no_scope",
        }
    }
}

/// The typed completion verdict and the facts it was decided from.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct CheckVerification {
    pub(crate) outcome: Option<AnalysisOutcomeKind>,
    pub(crate) findings: usize,
    pub(crate) exposed: usize,
    /// Every unmet condition, in [`VerificationRefusal`] order. Empty means
    /// complete.
    pub(crate) refusals: Vec<VerificationRefusal>,
    /// Set only when the one refusal is
    /// [`VerificationRefusal::UnexposedFindingsRemain`] and every unexposed
    /// finding is an analyzer limit no test edit can close (#14821): the
    /// per-class counts, in [`ExposureClass::ALL`] order, that the
    /// `verify=complete_with_limits` record discloses. `refusals` still names
    /// the refusal, so [`Self::is_complete`] stays strict.
    pub(crate) closable_limits: Option<Vec<(ExposureClass, usize)>>,
}

impl CheckVerification {
    /// Strict completion: every finding reads exposed and nothing refuses.
    pub(crate) fn is_complete(&self) -> bool {
        self.refusals.is_empty()
    }
}

/// Whether `finding` is an analyzer limit a test edit cannot close (#14821).
///
/// Fail-closed on every axis:
///
/// - only the three unknown classes, never `no_static_path` (an uncalled
///   owner is a test-side gap, #14820) and never a `weakly_exposed` /
///   `reachable_unrevealed` finding, even behind a named limit;
/// - only candidate-current, non-preview evidence whose related-test rows
///   were all retained (none packed away past the bounded list);
/// - never when a contributing related test that is not proximity-only
///   asserts only weakly (`weak` / `smoke`): strengthening it is still work
///   the agent can do (#11825);
/// - and only with positive evidence that a test runs the owner and pins
///   behavior exactly: at least one related test whose relation establishes
///   reach ([`crate::domain::RelationReason::establishes_reach`]) and that
///   either is a contributing row of `strong` or `medium` strength here, or
///   is an examined-only row (ripr ran the test and kept its first assertion
///   as its oracle text) of a test that is a
///   contributing, reaching `strong` / `medium` row on another finding of
///   the same owner function in the run. An examined-only row alone proves
///   nothing: its oracle text is just the test's first assertion, which may
///   be a smoke `is_ok()`. A static limit's reaching test is often
///   examined-only, so the same-owner cross-check is what lets a test that
///   pins that function vouch for it. An examined-only row is read by its
///   role alone: what it matched or failed to credit is not asked of it. A
///   limit no test reaches, or whose reaching contributing rows assert
///   nothing or have an assertion ripr refused to credit
///   (`assertion_not_credited`, strength `none`), is not a finished
///   workflow.
///
/// One base-side finding qualifies besides candidate-current ones (#15274
/// repro 6): the `static_unknown` twin of a removed line whose replacement,
/// at the same owner, file and line, has an `exposed` candidate-current
/// finding in this run (`replaced`). The twin is kept on purpose when the
/// replacement's family does not model the replaced value (an operator or
/// clamp change read as `call_deletion`, #7807), and no test edit can reach
/// the deleted text; the same reach and exact-pin rules still apply to it.
fn is_test_unclosable_limit(
    finding: &Finding,
    exact_tests: &ExactTests<'_>,
    replaced: &ReplacedLines<'_>,
    added: Option<&AddedTests<'_>>,
) -> bool {
    let owner_is_function = finding.probe.owner.is_some();
    // #20302: when the run knows which tests its diff adds, a current limit
    // finishes the loop only through a test this diff added. A test that
    // was already there pinned the function before the change and says
    // nothing about the changed line.
    let added = added.filter(|_| takes_the_added_test_rule(finding, replaced));
    let contributing = || {
        finding
            .related_tests
            .iter()
            .filter(|test| test.is_contributing())
    };
    let replaced_twin = finding.source_currentness == SourceCurrentness::BaseDeleted
        && finding.class == ExposureClass::StaticUnknown
        && finding.probe.owner.as_ref().is_some_and(|owner| {
            replaced.contains(&(
                owner.0.as_str(),
                finding.probe.location.file.as_path(),
                finding.probe.location.line,
            ))
        });
    (finding.is_candidate_actionable() || replaced_twin)
        && matches!(
            finding.class,
            ExposureClass::StaticUnknown
                | ExposureClass::InfectionUnknown
                | ExposureClass::PropagationUnknown
        )
        && finding.language_status != Some(LanguageStatus::Preview)
        // Rows packed away by the bounded related-test list could hide a weak
        // assertion the veto below must see (#14821 review). An exact test
        // this diff added is the strengthening that veto asks for, so the
        // added-test rule does not need every older row (#20302).
        && (added.is_some() || finding.related_tests_total() <= finding.related_tests.len())
        && !contributing().any(|test| {
            !test
                .relation_reason
                .is_some_and(crate::domain::RelationReason::is_proximity_only)
                && matches!(
                    test.oracle_strength,
                    OracleStrength::Weak | OracleStrength::Smoke
                )
        })
        && finding.related_tests.iter().any(|test| {
            reaches(test, owner_is_function)
                && added.is_none_or(|added| added.contains(test))
                // #15274 repro 6: a removed line's twin carries a
                // contributing row its probe could not grade (`unknown`);
                // only that row may use the voucher below. `none`, weak and
                // smoke rows, and every row of any other finding, keep the
                // ordinary rule.
                // #20302: so may the ungraded row of a test this diff added,
                // which a `static_unknown` probe has no oracle model to
                // grade; the voucher still needs that same test to pin the
                // owner exactly on another finding.
                && if test.is_contributing()
                    && !((replaced_twin || added.is_some())
                        && test.oracle_strength == OracleStrength::Unknown)
                {
                    pins_exactly(test)
                } else {
                    // Row eligibility reads the role, never `miss`
                    // (the role-test control 7): an examined-only row
                    // counts only through a same-owner exact voucher.
                    finding.probe.owner.as_ref().is_some_and(|owner| {
                            exact_tests.contains(&(
                                owner.0.as_str(),
                                test.file.as_path(),
                                test.name.as_str(),
                                test.line,
                            ))
                        })
                }
        })
}

/// Whether `finding` is a limit the added-test rule governs (#20302): a
/// current finding on a function, with no named static limit, on a line no
/// other finding reads `exposed` on. A named limit says tests cannot settle
/// it, so asking for a test there would be wrong; it keeps the diff-blind
/// rule, as does a module-level owner, which no test "calls".
fn takes_the_added_test_rule(finding: &Finding, exposed: &ReplacedLines<'_>) -> bool {
    finding.is_candidate_actionable()
        && finding.static_limit_kind.is_none()
        && finding.probe.owner.is_some()
        && !has_exposed_sibling(finding, exposed)
}

/// Whether another finding of this run reads `exposed` at `finding`'s own
/// owner, file and line (`exposed`, the [`ReplacedLines`] set).
fn has_exposed_sibling(finding: &Finding, exposed: &ReplacedLines<'_>) -> bool {
    finding.probe.owner.as_ref().is_some_and(|owner| {
        exposed.contains(&(
            owner.0.as_str(),
            finding.probe.location.file.as_path(),
            finding.probe.location.line,
        ))
    })
}

/// (owner, test file, test name, test start line) for each test that is a
/// contributing, reaching `strong` / `medium` row on a non-withheld,
/// candidate-current, non-preview finding of that owner in the run. Keyed by
/// owner so a test that pins one function exactly never vouches for an
/// unasserted call to another, and by the producer's full test identity
/// (name, file, start line) so same-named tests in different inline modules
/// stay distinct (#14821 review).
type ExactTests<'a> = std::collections::BTreeSet<(&'a str, &'a std::path::Path, &'a str, usize)>;

/// (owner, file, line) of each non-withheld, candidate-current, non-preview
/// `exposed` finding: the replacements a base-side `static_unknown` twin may
/// stand beside (#15274 repro 6).
type ReplacedLines<'a> = std::collections::BTreeSet<(&'a str, &'a std::path::Path, usize)>;

fn reaches(test: &crate::domain::RelatedTest, owner_is_function: bool) -> bool {
    test.relation_reason
        .is_some_and(|reason| reason.establishes_reach(owner_is_function))
}

fn pins_exactly(test: &crate::domain::RelatedTest) -> bool {
    test.is_contributing()
        && matches!(
            test.oracle_strength,
            OracleStrength::Strong | OracleStrength::Medium
        )
}

impl CheckOutput {
    /// Complete requires a present closed `complete_*` outcome with behavior in
    /// scope, equal full findings/exposed counts, and no unanalyzed working
    /// tree, untracked enabled-language source, partial or no-scope
    /// condition. Anything else refuses with every reason named; empty
    /// findings alone never establish completion. Gitignored source is
    /// disclosed by the notes but never refuses.
    pub(crate) fn verification(&self) -> CheckVerification {
        use AnalysisOutcomeKind::{CompleteNoFindings, CompleteWithFindings};
        let outcome = self.analysis_outcome.as_ref().map(|outcome| outcome.kind);
        let mut refusals = Vec::new();
        match outcome {
            None => refusals.push(VerificationRefusal::OutcomeMissing),
            Some(CompleteNoFindings | CompleteWithFindings) => {}
            Some(kind) if kind.is_complete() => {
                refusals.push(VerificationRefusal::NoBehaviorInScope);
            }
            Some(_) => refusals.push(VerificationRefusal::AnalysisIncomplete),
        }
        if self.summary.findings != self.summary.exposed {
            refusals.push(VerificationRefusal::UnexposedFindingsRemain);
        }
        if self.unanalyzed_working_tree {
            refusals.push(VerificationRefusal::UnanalyzedWorkingTree);
        }
        if self.untracked_enabled_language_source_present() {
            refusals.push(VerificationRefusal::UntrackedSourceExcluded);
        }
        if self.partial_scope.is_some() {
            refusals.push(VerificationRefusal::PartialScope);
        }
        if self.no_scope_provided {
            refusals.push(VerificationRefusal::NoScope);
        }
        let closable_limits = (refusals == [VerificationRefusal::UnexposedFindingsRemain])
            .then(|| self.test_unclosable_limits())
            .flatten();
        CheckVerification {
            outcome,
            findings: self.summary.findings,
            exposed: self.summary.exposed,
            refusals,
            closable_limits,
        }
    }

    /// Per-class counts of the unexposed findings when every one of them is
    /// an analyzer limit no test can close (#14821), else `None`. The counts
    /// must reconcile with the full summary: exposed findings in the list
    /// equal `summary.exposed`, and exposed plus limits equal
    /// `summary.findings`. A withheld (suppressed or opted-out) unexposed
    /// finding never completes, so a policy cannot legitimize a gap.
    fn test_unclosable_limits(&self) -> Option<Vec<(ExposureClass, usize)>> {
        let withheld = self.withheld_finding_ids();
        let exact_tests: ExactTests<'_> = self
            .findings
            .iter()
            // A withheld finding contributes no exact row, so a voucher that
            // was opted out or suppressed vouches for nothing. The count
            // checks below already refuse a run that withholds an exposed
            // finding (the summary counts it), which makes this filter
            // redundant today; it keeps the voucher rule true on its own,
            // should the summary ever count only reported findings.
            .filter(|finding| {
                !withheld.contains(finding.id.as_str())
                    && finding.is_candidate_actionable()
                    && finding.language_status != Some(LanguageStatus::Preview)
            })
            .filter_map(|finding| Some((finding.probe.owner.as_ref()?.0.as_str(), finding)))
            .flat_map(|(owner, finding)| {
                finding
                    .related_tests
                    .iter()
                    .filter(|test| pins_exactly(test) && reaches(test, true))
                    .map(move |test| (owner, test.file.as_path(), test.name.as_str(), test.line))
            })
            .collect();
        let replaced = self.exposed_lines(&withheld);
        let added = AddedTests::of(self);
        let mut exposed = 0usize;
        let mut limits: Vec<(ExposureClass, usize)> = Vec::new();
        for finding in &self.findings {
            let is_withheld = withheld.contains(finding.id.as_str());
            if finding.class == ExposureClass::Exposed {
                if !is_withheld {
                    exposed += 1;
                }
                continue;
            }
            if is_withheld
                || !is_test_unclosable_limit(finding, &exact_tests, &replaced, added.as_ref())
            {
                return None;
            }
            match limits.iter_mut().find(|(class, _)| *class == finding.class) {
                Some((_, count)) => *count += 1,
                None => limits.push((finding.class.clone(), 1)),
            }
        }
        let limited: usize = limits.iter().map(|(_, count)| count).sum();
        if limited == 0
            || exposed != self.summary.exposed
            || exposed + limited != self.summary.findings
        {
            return None;
        }
        limits.sort_by_key(|(class, _)| {
            ExposureClass::ALL
                .iter()
                .position(|candidate| candidate == class)
        });
        Some(limits)
    }

    /// Owner, file and line of every counted, current, non-preview finding
    /// that reads `exposed`.
    fn exposed_lines<'a>(
        &'a self,
        withheld: &std::collections::BTreeSet<&str>,
    ) -> ReplacedLines<'a> {
        self.findings
            .iter()
            .filter(|finding| {
                finding.class == ExposureClass::Exposed
                    && !withheld.contains(finding.id.as_str())
                    && finding.is_candidate_actionable()
                    && finding.language_status != Some(LanguageStatus::Preview)
            })
            .filter_map(|finding| {
                Some((
                    finding.probe.owner.as_ref()?.0.as_str(),
                    finding.probe.location.file.as_path(),
                    finding.probe.location.line,
                ))
            })
            .collect()
    }

    /// The analyzer limits that still await a first test from this diff
    /// (#20302), in finding order.
    ///
    /// A current, non-preview finding of an unknown class with no named
    /// static limit, on a function this diff adds no reaching test for. ripr
    /// already names a test as the route for such a finding; this says the
    /// diff has not taken that route yet, so the loop has one bounded round
    /// of work instead of none. Once a test the diff adds reaches the owner,
    /// the finding leaves this list whatever that test asserts, and
    /// [`Self::verification`] alone decides whether the loop may finish.
    ///
    /// Empty when the run carries no changed-line index (nothing is known
    /// about which tests are new), and for a line another finding already
    /// reads `exposed` on. It changes no class, stage or count.
    pub(crate) fn limits_awaiting_a_test(&self) -> Vec<&Finding> {
        let Some(added) = AddedTests::of(self) else {
            return Vec::new();
        };
        let withheld = self.withheld_finding_ids();
        let exposed = self.exposed_lines(&withheld);
        let attempted: std::collections::BTreeSet<&str> = self
            .findings
            .iter()
            .filter(|finding| {
                finding
                    .related_tests
                    .iter()
                    .any(|test| added.contains(test) && reaches(test, true))
            })
            .filter_map(|finding| Some(finding.probe.owner.as_ref()?.0.as_str()))
            .collect();
        self.findings
            .iter()
            .filter(|finding| {
                !withheld.contains(finding.id.as_str())
                    && finding.is_candidate_actionable()
                    && matches!(
                        finding.class,
                        ExposureClass::StaticUnknown
                            | ExposureClass::InfectionUnknown
                            | ExposureClass::PropagationUnknown
                    )
                    && finding.language_status != Some(LanguageStatus::Preview)
                    && takes_the_added_test_rule(finding, &exposed)
                    && finding
                        .probe
                        .owner
                        .as_ref()
                        .is_some_and(|owner| !attempted.contains(owner.0.as_str()))
            })
            .collect()
    }

    /// Whether an untracked routed path belongs to a language this run
    /// enabled; see [`Self::untracked_enabled_language_source`].
    fn untracked_enabled_language_source_present(&self) -> bool {
        self.untracked_enabled_language_source().next().is_some()
    }

    /// The untracked routed paths in a language this run enabled: the fact
    /// behind [`VerificationRefusal::UntrackedSourceExcluded`], for surfaces
    /// that also name the files (#20830). An agent's new file stays untracked
    /// until `git add -N`, so it is exactly the edit a working-tree diff would
    /// silently miss; a stray untracked file in a disabled language would not
    /// be analyzed even if staged, so it does not block completion. The
    /// enabled set is the one the producer recorded for this run
    /// (`AnalysisOutcome::check_findings_inputs.languages`); when it is
    /// unknown, every untracked routed path counts (fail closed).
    pub(crate) fn untracked_enabled_language_source(&self) -> impl Iterator<Item = &str> {
        let enabled = self
            .analysis_outcome
            .as_ref()
            .and_then(|outcome| outcome.check_findings_inputs.as_ref())
            .map(|inputs| inputs.languages.as_slice());
        self.untracked_working_tree_source_paths
            .iter()
            .filter(move |path| match enabled {
                None => true,
                Some(enabled) => crate::analysis::language::route(std::path::Path::new(path))
                    .is_some_and(|language| enabled.contains(&language)),
            })
            .map(String::as_str)
    }
}

#[cfg(test)]
mod tests;
