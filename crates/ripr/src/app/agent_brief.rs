mod bounded;
pub(crate) use bounded::{BoundedAgentBrief, RETENTION_OVERFLOW_WARNING};

use crate::analysis::seams::{SeamGripClass, SeamKind};
use crate::analysis::test_grip_evidence::{RelatedTestGrip, RelationConfidence};
use crate::analysis::{ClassifiedSeam, RepoSeam};
use crate::config::{ConfigSeverity, RiprConfig};
use crate::output::review_comments::is_test_like_path;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(crate) const DEFAULT_AGENT_BRIEF_MAX_SEAMS: usize = 3;
pub(crate) const AGENT_BRIEF_HARD_MAX_SEAMS: usize = 10;
const RELATED_TEST_ASSERTION_WINDOW_LINES: usize = 12;
/// Hidden matching seams named one per warning before the rest are
/// counted per reason.
const AGENT_BRIEF_MAX_NAMED_OMISSIONS: usize = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AgentBriefWorkingSetSource {
    Diff,
    Base,
    Files,
    SeamId,
}

impl AgentBriefWorkingSetSource {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Diff => "diff",
            Self::Base => "base",
            Self::Files => "files",
            Self::SeamId => "seam_id",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AgentBriefLine {
    pub(crate) file: PathBuf,
    pub(crate) line: usize,
}

impl AgentBriefLine {
    pub(crate) fn new(file: impl Into<PathBuf>, line: usize) -> Self {
        Self {
            file: file.into(),
            line,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AgentBriefChangedOwner {
    pub(crate) file: PathBuf,
    pub(crate) line: usize,
    pub(crate) owner: String,
    /// First and last line of the owner function's span; `None` when it was
    /// not resolved.
    pub(crate) owner_lines: Option<(usize, usize)>,
}

impl AgentBriefChangedOwner {
    pub(crate) fn new(file: impl Into<PathBuf>, line: usize, owner: impl Into<String>) -> Self {
        Self {
            file: file.into(),
            line,
            owner: owner.into(),
            owner_lines: None,
        }
    }

    pub(crate) fn with_owner_lines(mut self, lines: (usize, usize)) -> Self {
        self.owner_lines = Some(lines);
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AgentBriefResolvedWorkingSet {
    pub(crate) source: AgentBriefWorkingSetSource,
    pub(crate) files: Vec<PathBuf>,
    pub(crate) changed_lines: Vec<AgentBriefLine>,
    /// Disclosure only: removed test lines must never enter placement or
    /// recommendation matching as if they were current source locations.
    /// None retains legacy disclosure for callers without diff attribution.
    pub(crate) changed_tests: Option<crate::analysis::DiffTestChanges>,
    pub(crate) changed_owners: Vec<AgentBriefChangedOwner>,
    /// Every owner function whose span contains a changed line, including
    /// outer owners of a nested function. `changed_owners` keeps only the
    /// innermost owner per line. Empty when owner spans were not resolved;
    /// consumers must then treat owner-span overlap as unknown, not as true.
    pub(crate) enclosing_owners: Vec<AgentBriefChangedOwner>,
    /// Header line of every function whose span contains a changed line.
    /// When `Some`, the file-level related-test why-now credits only a
    /// related test edited by the diff (its header is listed here) in a file
    /// that has changed lines (#12940). `None` means edit attribution is
    /// unknown, and every related test in a working-set file still counts.
    pub(crate) edited_function_headers: Option<Vec<AgentBriefLine>>,
    pub(crate) base: Option<String>,
    pub(crate) diff: Option<PathBuf>,
    pub(crate) seam_id: Option<String>,
    /// Every path a diff-derived working set changed, including files whose
    /// hunks only remove lines and pure renames (#13791). `files` keeps only
    /// added-line files for seam placement; this list feeds the preview-only
    /// language classification alone. `None` when no diff was read, or when
    /// the diff deleted a whole file, so that classification stays generic.
    pub(crate) changed_paths: Option<Vec<PathBuf>>,
}

impl AgentBriefResolvedWorkingSet {
    pub(crate) fn diff(diff: impl Into<PathBuf>, changed_lines: Vec<AgentBriefLine>) -> Self {
        let files = files_from_changed_lines(&changed_lines);
        Self {
            source: AgentBriefWorkingSetSource::Diff,
            files,
            changed_lines,
            changed_tests: Default::default(),
            changed_owners: Vec::new(),
            enclosing_owners: Vec::new(),
            edited_function_headers: None,
            base: None,
            diff: Some(diff.into()),
            seam_id: None,
            changed_paths: None,
        }
    }

    pub(crate) fn base(base: impl Into<String>, changed_lines: Vec<AgentBriefLine>) -> Self {
        let files = files_from_changed_lines(&changed_lines);
        Self {
            source: AgentBriefWorkingSetSource::Base,
            files,
            changed_lines,
            changed_tests: Default::default(),
            changed_owners: Vec::new(),
            enclosing_owners: Vec::new(),
            edited_function_headers: None,
            base: Some(base.into()),
            diff: None,
            seam_id: None,
            changed_paths: None,
        }
    }

    pub(crate) fn files(files: Vec<PathBuf>) -> Self {
        Self {
            source: AgentBriefWorkingSetSource::Files,
            files,
            changed_lines: Vec::new(),
            changed_tests: Default::default(),
            changed_owners: Vec::new(),
            enclosing_owners: Vec::new(),
            edited_function_headers: None,
            base: None,
            diff: None,
            seam_id: None,
            changed_paths: None,
        }
    }

    pub(crate) fn seam_id(seam_id: impl Into<String>) -> Self {
        Self {
            source: AgentBriefWorkingSetSource::SeamId,
            files: Vec::new(),
            changed_lines: Vec::new(),
            changed_tests: Default::default(),
            changed_owners: Vec::new(),
            enclosing_owners: Vec::new(),
            edited_function_headers: None,
            base: None,
            diff: None,
            seam_id: Some(seam_id.into()),
            changed_paths: None,
        }
    }

    pub(crate) fn with_changed_owners(mut self, owners: Vec<AgentBriefChangedOwner>) -> Self {
        self.changed_owners = owners;
        self
    }

    pub(crate) fn with_changed_tests(mut self, changes: crate::analysis::DiffTestChanges) -> Self {
        self.changed_tests = Some(changes);
        self
    }

    pub(crate) fn with_edited_function_headers(
        mut self,
        headers: Option<Vec<AgentBriefLine>>,
    ) -> Self {
        self.edited_function_headers = headers;
        self
    }

    pub(crate) fn with_enclosing_owners(mut self, owners: Vec<AgentBriefChangedOwner>) -> Self {
        self.enclosing_owners = owners;
        self
    }

    pub(crate) fn with_changed_paths(mut self, paths: Option<Vec<PathBuf>>) -> Self {
        self.changed_paths = paths;
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AgentBriefWhyNowReason {
    ChangedLineIntersectsSeam,
    ChangedOwnerFunction,
    ChangedTestForRelatedSeam,
    ChangedAssertionNearRelatedTest,
    SameFileSeam,
    ExplicitSeamId,
    RepoActionableFallback,
}

impl AgentBriefWhyNowReason {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::ChangedLineIntersectsSeam => "changed_line_intersects_seam",
            Self::ChangedOwnerFunction => "changed_owner_function",
            Self::ChangedTestForRelatedSeam => "changed_test_for_related_seam",
            Self::ChangedAssertionNearRelatedTest => "changed_assertion_near_related_test",
            Self::SameFileSeam => "same_file_seam",
            Self::ExplicitSeamId => "explicit_seam_id",
            Self::RepoActionableFallback => "repo_actionable_fallback",
        }
    }
}

const AGENT_BRIEF_WHY_NOW_REASON_VOCABULARY: [AgentBriefWhyNowReason; 7] = [
    AgentBriefWhyNowReason::ChangedLineIntersectsSeam,
    AgentBriefWhyNowReason::ChangedOwnerFunction,
    AgentBriefWhyNowReason::ChangedTestForRelatedSeam,
    AgentBriefWhyNowReason::ChangedAssertionNearRelatedTest,
    AgentBriefWhyNowReason::SameFileSeam,
    AgentBriefWhyNowReason::ExplicitSeamId,
    AgentBriefWhyNowReason::RepoActionableFallback,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AgentBriefWhyNowConfidence {
    High,
    Medium,
    Low,
    Unknown,
}

impl AgentBriefWhyNowConfidence {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::High => "high",
            Self::Medium => "medium",
            Self::Low => "low",
            Self::Unknown => "unknown",
        }
    }
}

const AGENT_BRIEF_WHY_NOW_CONFIDENCE_VOCABULARY: [AgentBriefWhyNowConfidence; 4] = [
    AgentBriefWhyNowConfidence::High,
    AgentBriefWhyNowConfidence::Medium,
    AgentBriefWhyNowConfidence::Low,
    AgentBriefWhyNowConfidence::Unknown,
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AgentBriefWhyNow {
    pub(crate) reason: AgentBriefWhyNowReason,
    pub(crate) confidence: AgentBriefWhyNowConfidence,
    pub(crate) evidence: String,
}

#[derive(Clone, Debug)]
pub(crate) struct AgentBriefSelectedSeam<'a> {
    pub(crate) seam: &'a ClassifiedSeam,
    pub(crate) why_now: AgentBriefWhyNow,
    /// #14683: a head-only match-arm seam's same-line arm result
    /// (`Size::Medium =>` gives `450`), read by
    /// [`attach_agent_brief_arm_results`] after selection. `None` when not
    /// read, or for any other seam.
    pub(crate) arm_result: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct AgentBriefSelection<'a> {
    pub(crate) requested: usize,
    pub(crate) returned: usize,
    pub(crate) default: usize,
    pub(crate) hard_cap: usize,
    pub(crate) top_seams: Vec<AgentBriefSelectedSeam<'a>>,
    pub(crate) warnings: Vec<String>,
    /// Visible seams dropped by the brief cap. Absence of such a seam from
    /// the rendered guidance is not evidence that it was resolved (#9301).
    pub(crate) omitted_by_cap: usize,
    /// Working-set seams dropped by policy (configured off, static
    /// limitation, not agent-visible). Like cap omissions, their absence is
    /// not evidence of resolution (#9301).
    pub(crate) omitted_by_policy: usize,
    /// The part of `omitted_by_policy` withheld because static evidence is
    /// opaque or unknown at a stage (or names an unresolved panic outcome or
    /// framework oracle). These are changed seams ripr could not judge, so a
    /// consumer must not read their absence as a clean result (#14082).
    pub(crate) omitted_static_limited: usize,
    /// The part of `omitted_by_policy` whose class is `strongly_gripped`
    /// (configured off, the default, or simply not a gap). ripr evaluated
    /// these seams and found a discriminating test, so a baseline gap whose
    /// seam is now among them was resolved, not dropped unread (#18050).
    pub(crate) omitted_strongly_gripped: usize,
    /// How many of the other policy omissions each owner function holds:
    /// everything in `omitted_by_policy` except the strongly gripped part.
    /// ripr did not judge these seams a tested or listed gap, so a baseline
    /// entry in one of these functions may be among them, and an entry in any
    /// other function is not (#21190).
    pub(crate) omitted_unresolved_owners: BTreeMap<String, usize>,
    /// The functions among `omitted_unresolved_owners` the base may not have.
    /// The code of a gap elsewhere may have moved there (#21190).
    pub(crate) omitted_unresolved_new_owners: BTreeSet<String>,
    /// The gap-class seams among `omitted_by_policy` that sit on a changed
    /// line or in a changed owner and were withheld as static limitations,
    /// itemized so PR guidance discloses each one by name (#13892).
    pub(crate) withheld_changed_gaps: Vec<AgentBriefWithheldChangedGap>,
    /// The changed functions no seam of `omitted_static_limited` sits in
    /// (#20321). A consumer reading an absent gap in one of them does not
    /// have to refuse on that count, which covers the whole diff scope.
    pub(crate) fully_judged_changed_functions: Vec<AgentBriefJudgedFunction>,
}

/// A changed function and its span (#20321).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct AgentBriefJudgedFunction {
    pub(crate) file: String,
    pub(crate) start_line: usize,
    pub(crate) end_line: usize,
    pub(crate) owner: String,
}

/// The functions the diff changed whose span holds none of `unjudged` (the
/// normalized file and line of every static-limited omission).
///
/// Fail closed: an owner with no resolved span is left out, and so is a
/// function whose span overlaps one that holds an unjudged seam. A card for a
/// nested function's seam can sit on its outer function's changed line and the
/// other way round, so neither of the two may vouch for a comment.
fn fully_judged_changed_functions(
    working_set: &AgentBriefResolvedWorkingSet,
    unjudged: &BTreeSet<(String, usize)>,
) -> Vec<AgentBriefJudgedFunction> {
    let functions = working_set
        .enclosing_owners
        .iter()
        .filter_map(|owner| {
            let (start_line, end_line) = owner.owner_lines?;
            Some(AgentBriefJudgedFunction {
                file: normalized_path(&owner.file),
                start_line,
                end_line,
                owner: owner.owner.clone(),
            })
        })
        .collect::<BTreeSet<_>>();
    let (unclear, clear): (Vec<_>, Vec<_>) = functions.into_iter().partition(|function| {
        unjudged
            .range((function.file.clone(), function.start_line)..)
            .next()
            .is_some_and(|(file, line)| *file == function.file && *line <= function.end_line)
    });
    clear
        .into_iter()
        .filter(|function| {
            !unclear.iter().any(|other| {
                other.file == function.file
                    && other.start_line <= function.end_line
                    && function.start_line <= other.end_line
            })
        })
        .collect()
}

impl AgentBriefSelection<'_> {
    /// Whether a changed line reaches every named seam. That is the only
    /// selection in which the brief may call the seam values changed code: a
    /// seam asked for by its ID, a repository fallback after a comment-only
    /// or unrelated change, and a seam chosen for its owner, its test or its
    /// file are read from the current source all the same (#15361 review).
    pub(crate) fn every_seam_is_on_a_changed_line(&self) -> bool {
        self.top_seams
            .iter()
            .all(|seam| seam.why_now.reason == AgentBriefWhyNowReason::ChangedLineIntersectsSeam)
    }
}

/// Reason PR guidance names for an [`AgentBriefWithheldChangedGap`] ripr could
/// not judge.
pub(crate) const WITHHELD_CHANGED_GAP_REASON: &str = "static_limitation";
/// Reason for one that severity settings switched off (#21216).
pub(crate) const SEVERITY_OFF_CHANGED_GAP_REASON: &str = "severity_off";

/// A gap-class or static-limitation-class seam on a changed line or in a
/// changed owner that selection withheld as a static limitation (#13892,
/// #20315), or a gap-class one whose class severity settings switched off
/// (#21216).
///
/// `ripr check` can still list the changed behavior (for example an owner no
/// test calls whose boundary operand is computed), so PR guidance must not
/// drop it silently. This does not reclassify the seam or grant a repair
/// route: the omission decision stays [`AgentBriefOmission::for_entry`], and
/// this record only carries fixed-size identity plus the named limitation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AgentBriefWithheldChangedGap {
    pub(crate) on_changed_line: bool,
    pub(crate) owner: String,
    pub(crate) seam_id: String,
    pub(crate) file: PathBuf,
    pub(crate) line: usize,
    /// The seam's source expression, which may run past `line`. Read to
    /// match a `ripr check` finding on a later line of it; not rendered.
    pub(crate) expression: String,
    /// The seam's grip class (`ungripped`, `weakly_gripped`, ...), the
    /// vocabulary the gate's policy eligibility reads. User-facing text maps
    /// it to exposure words through `gap_vocabulary::present_exposure_class`.
    pub(crate) class: String,
    pub(crate) reason: &'static str,
    pub(crate) message: String,
}

impl AgentBriefWithheldChangedGap {
    fn for_omission(
        entry: &ClassifiedSeam,
        working_set: &NormalizedAgentBriefWorkingSet<'_>,
        omission: AgentBriefOmission,
    ) -> Option<Self> {
        // Membership is checked directly, not through the ranked why-now
        // reason: a changed related-test line outranks a changed owner there,
        // and must not hide a changed owner's withheld gap.
        let file = normalized_path(entry.seam.file());
        let on_changed_line = working_set.changed_lines.iter().any(|(changed, line)| {
            changed == &file
                && seam_span_contains(
                    entry.seam.display_line(),
                    entry.seam.expression(),
                    line.line,
                )
        });
        if !on_changed_line && matching_changed_owner(&entry.seam, working_set).is_none() {
            return None;
        }
        let gap = |class: SeamGripClass, reason, message| Self {
            on_changed_line,
            owner: entry.seam.owner().to_string(),
            seam_id: entry.seam.id().as_str().to_string(),
            file: entry.seam.file().to_path_buf(),
            line: entry.seam.display_line(),
            expression: entry.seam.expression().to_string(),
            class: class.as_str().to_string(),
            reason,
            message,
        };
        let class = match omission {
            // Only a class that names a gap. `strongly_gripped` is off by
            // default, and a class ripr could not judge names no gap.
            AgentBriefOmission::ConfiguredOff(class)
                if class.is_headline_eligible() && !class.is_static_limitation() =>
            {
                return Some(gap(
                    class,
                    SEVERITY_OFF_CHANGED_GAP_REASON,
                    format!(
                        "Changed {} seam in {} is not reported because severity settings in \
                         ripr.toml switch {} seams off here. The gap is still there; a review \
                         can show it again once the setting is removed.",
                        crate::output::gap_vocabulary::present_exposure_class(class.as_str()),
                        entry.seam.owner(),
                        class.as_str()
                    ),
                ));
            }
            AgentBriefOmission::EvidenceLimited(class)
            | AgentBriefOmission::PanicOutcomeUnresolved(class)
            | AgentBriefOmission::FrameworkOracleUnresolved(class) => class,
            // `*_unknown` and `opaque` classes are static limitations by
            // name: ripr could not judge the seam, so its absence must be
            // disclosed like any other withheld changed gap (#20315).
            AgentBriefOmission::NotActionable(class) if class.is_static_limitation() => class,
            AgentBriefOmission::ConfiguredOff(_) | AgentBriefOmission::NotActionable(_) => {
                return None;
            }
        };
        let mut categories = crate::output::evidence_record::static_limitations_for(entry)
            .into_iter()
            .map(|limitation| limitation.category)
            .collect::<Vec<_>>();
        categories.dedup();
        let categories = if categories.is_empty() {
            "opaque or unknown stage evidence".to_string()
        } else {
            categories.join(", ")
        };
        Some(gap(
            class,
            WITHHELD_CHANGED_GAP_REASON,
            format!(
                "Changed {} seam in {} is withheld from repair guidance as a static \
                 limitation ({categories}). Its absence from comments is not evidence the gap \
                 is resolved; `ripr check` can still list this changed behavior.",
                crate::output::gap_vocabulary::present_exposure_class(class.as_str()),
                entry.seam.owner()
            ),
        ))
    }
}

/// Whether `line` falls inside a seam expression that starts on `start`.
pub(crate) fn seam_span_contains(start: usize, expression: &str, line: usize) -> bool {
    line >= start && line - start <= expression.matches('\n').count()
}

fn sort_withheld_changed_gaps(gaps: &mut [AgentBriefWithheldChangedGap]) {
    gaps.sort_by(|left, right| {
        (left.file.as_path(), left.line, left.seam_id.as_str()).cmp(&(
            right.file.as_path(),
            right.line,
            right.seam_id.as_str(),
        ))
    });
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct AgentBriefPolicy<'a> {
    config: &'a RiprConfig,
}

impl<'a> AgentBriefPolicy<'a> {
    pub(crate) fn from_config(config: &'a RiprConfig) -> Self {
        Self { config }
    }

    fn severity_for(self, class: SeamGripClass, file: &Path) -> ConfigSeverity {
        self.config.severity().for_seam_in(class, file)
    }

    pub(crate) fn omission_reason_for_class(
        self,
        class: SeamGripClass,
        file: Option<&Path>,
    ) -> Option<String> {
        let configured_off = match file {
            Some(path) => matches!(self.severity_for(class, path), ConfigSeverity::Off),
            None => matches!(self.config.severity().for_seam(class), ConfigSeverity::Off),
        };
        if configured_off {
            return Some(format!(
                "is configured off for {} seams and is not included in agent results",
                class.as_str()
            ));
        }

        if !is_agent_result_visible(class) {
            return Some(format!(
                "is {} and is not included in agent results",
                class.as_str()
            ));
        }

        None
    }
}

pub(crate) fn select_agent_brief_seams<'a>(
    classified: &'a [ClassifiedSeam],
    working_set: &AgentBriefResolvedWorkingSet,
    requested_max: usize,
    policy: AgentBriefPolicy<'_>,
) -> AgentBriefSelection<'a> {
    debug_assert_eq!(AGENT_BRIEF_WHY_NOW_REASON_VOCABULARY.len(), 7);
    debug_assert_eq!(AGENT_BRIEF_WHY_NOW_CONFIDENCE_VOCABULARY.len(), 4);

    let max_seams = normalize_requested_max(requested_max);
    let mut warnings = Vec::new();
    let mut direct = direct_candidates(classified, working_set, policy, &mut warnings);

    if direct.candidates.is_empty() && direct.allow_fallback {
        direct.candidates = fallback_candidates(classified, policy);
        // Say "showing" only when the fallback has something to show; an
        // empty brief under that warning reads as a filtering bug. The empty
        // case names only what the brief saw: seams configured `off` or past
        // the inventory limit are not evidence that none exist.
        warnings.push(if direct.candidates.is_empty() {
            format!(
                "No seams matched the requested scope (source: {}), and no other \
                 agent-actionable seam in the analyzed inventory is visible under the \
                 current config.",
                working_set.source.as_str()
            )
        } else {
            format!(
                "No seams matched the requested scope (source: {}); showing all \
                 repo-actionable seams instead — this is NOT a scoped result.",
                working_set.source.as_str()
            )
        });
    }

    direct
        .candidates
        .sort_by(|left, right| compare_selected(left, right, policy));
    let folded = fold_return_value_twins(&mut direct.candidates);
    if let Some(warning) = folded_twin_warning(folded) {
        warnings.push(warning);
    }
    let omitted_by_cap = direct.candidates.len().saturating_sub(max_seams);
    if omitted_by_cap > 0 {
        warnings.push(format!(
            "{omitted_by_cap} additional visible seams were omitted by the brief cap"
        ));
    }
    direct.candidates.truncate(max_seams);

    let returned = direct.candidates.len();
    AgentBriefSelection {
        requested: requested_max,
        returned,
        default: DEFAULT_AGENT_BRIEF_MAX_SEAMS,
        hard_cap: AGENT_BRIEF_HARD_MAX_SEAMS,
        top_seams: direct.candidates,
        warnings,
        omitted_by_cap,
        omitted_by_policy: direct.omitted_by_policy,
        withheld_changed_gaps: direct.withheld_changed_gaps,
        fully_judged_changed_functions: fully_judged_changed_functions(
            working_set,
            &direct.unjudged_lines,
        ),
        omitted_static_limited: direct.omitted_static_limited,
        omitted_strongly_gripped: direct.omitted_strongly_gripped,
        omitted_unresolved_new_owners: new_owners(working_set, &direct.omitted_unresolved_owners),
        omitted_unresolved_owners: direct.omitted_unresolved_owners,
    }
}

/// #14702: on a changed `return Err(..)` line the analyzer emits a
/// `return_value` seam and an `error_variant` seam over the same expression.
/// The brief shows the error-variant seam and folds its return-value twin, so
/// the twin neither spends a brief slot nor counts as a seam omitted by the cap.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum TwinRole {
    ErrorVariant,
    ReturnValue,
}

/// The fold identity of a seam: its role and a key naming file, line, owner
/// and `Err(..)` text. A `return_value` seam keys only over a
/// `return Err(..)` statement; an `error_variant` seam keys over its
/// `Err(..)` constructor, which the producer stores bare, with or without a
/// leading `return` (both go through [`err_constructor`]). Seams of other
/// kinds, and seams over any other expression shape, never fold.
pub(super) fn twin_key(seam: &RepoSeam) -> Option<(TwinRole, String)> {
    let (role, expression) = match seam.kind() {
        SeamKind::ErrorVariant => (
            TwinRole::ErrorVariant,
            err_constructor(seam.expression())?.1,
        ),
        SeamKind::ReturnValue => match err_constructor(seam.expression())? {
            (true, expression) => (TwinRole::ReturnValue, expression),
            (false, _) => return None,
        },
        _ => return None,
    };
    Some((
        role,
        format!(
            "{}\n{}\n{}\n{}",
            normalized_path(seam.file()),
            seam.display_line(),
            seam.owner(),
            expression
        ),
    ))
}

/// The `Err(..)` text of an expression with its trailing `;` and an optional
/// leading `return` keyword removed, and whether that keyword was present;
/// `None` when what remains is not an `Err(..)` call.
fn err_constructor(expression: &str) -> Option<(bool, &str)> {
    let expression = expression.trim();
    let expression = expression
        .strip_suffix(';')
        .unwrap_or(expression)
        .trim_end();
    let (returned, expression) = match expression.strip_prefix("return") {
        Some(rest) if rest.starts_with(char::is_whitespace) => (true, rest.trim_start()),
        _ => (false, expression),
    };
    (expression.starts_with("Err(") && expression.ends_with(')')).then_some((returned, expression))
}

fn fold_return_value_twins(candidates: &mut Vec<AgentBriefSelectedSeam<'_>>) -> usize {
    let error_variants: std::collections::BTreeSet<String> = candidates
        .iter()
        .filter_map(|candidate| match twin_key(&candidate.seam.seam) {
            Some((TwinRole::ErrorVariant, key)) => Some(key),
            _ => None,
        })
        .collect();
    let before = candidates.len();
    candidates.retain(|candidate| {
        !matches!(
            twin_key(&candidate.seam.seam),
            Some((TwinRole::ReturnValue, key)) if error_variants.contains(&key)
        )
    });
    before - candidates.len()
}

pub(super) fn folded_twin_warning(folded: usize) -> Option<String> {
    (folded > 0).then(|| {
        let noun = if folded == 1 {
            "seam was"
        } else {
            "seams were"
        };
        format!("{folded} return_value {noun} folded into the error_variant seam on the same line")
    })
}

/// #14683: name each selected head-only match-arm seam's arm result, the
/// value a test must pin, read from the seam file under `root` with the
/// flow model's fail-closed same-line rule. Runs after selection, so at most
/// the brief cap's files are read, each once. An unreadable file, or a line
/// that no longer holds the seam's head, leaves the seam without one.
pub(crate) fn attach_agent_brief_arm_results(root: &Path, selection: &mut AgentBriefSelection<'_>) {
    let mut sources: std::collections::BTreeMap<PathBuf, Option<String>> =
        std::collections::BTreeMap::new();
    for selected in &mut selection.top_seams {
        let seam = &selected.seam.seam;
        if seam.kind() != crate::analysis::seams::SeamKind::MatchArm {
            continue;
        }
        if !sources.contains_key(seam.file()) {
            let content = std::fs::read_to_string(root.join(seam.file())).ok();
            sources.insert(seam.file().to_path_buf(), content);
        }
        selected.arm_result = sources
            .get(seam.file())
            .and_then(|source| source.as_deref())
            .and_then(|source| crate::analysis::match_arm_seam_result(seam, source));
    }
}

fn normalize_requested_max(requested: usize) -> usize {
    if requested == 0 {
        DEFAULT_AGENT_BRIEF_MAX_SEAMS
    } else {
        requested.min(AGENT_BRIEF_HARD_MAX_SEAMS)
    }
}

struct AgentBriefCandidateSelection<'a> {
    candidates: Vec<AgentBriefSelectedSeam<'a>>,
    allow_fallback: bool,
    omitted_by_policy: usize,
    withheld_changed_gaps: Vec<AgentBriefWithheldChangedGap>,
    omitted_static_limited: usize,
    omitted_strongly_gripped: usize,
    omitted_unresolved_owners: BTreeMap<String, usize>,
    /// Normalized file and line of each static-limited omission.
    unjudged_lines: BTreeSet<(String, usize)>,
}

fn direct_candidates<'a>(
    classified: &'a [ClassifiedSeam],
    working_set: &AgentBriefResolvedWorkingSet,
    policy: AgentBriefPolicy<'_>,
    warnings: &mut Vec<String>,
) -> AgentBriefCandidateSelection<'a> {
    if let Some(seam_id) = working_set.seam_id.as_deref() {
        return AgentBriefCandidateSelection {
            candidates: explicit_seam_candidate(classified, seam_id, policy, warnings),
            allow_fallback: false,
            omitted_by_policy: 0,
            withheld_changed_gaps: Vec::new(),
            omitted_static_limited: 0,
            omitted_strongly_gripped: 0,
            omitted_unresolved_owners: BTreeMap::new(),
            unjudged_lines: BTreeSet::new(),
        };
    }

    let mut candidates = Vec::new();
    let mut matched_working_set = false;
    let mut named_omissions = 0;
    let mut omitted_by_policy = 0usize;
    let mut withheld_changed_gaps = Vec::new();
    let mut omitted_static_limited = 0usize;
    let mut omitted_strongly_gripped = 0usize;
    let mut omitted_unresolved_owners = BTreeMap::new();
    let mut unjudged_lines = BTreeSet::new();
    let mut more_omissions: Vec<(AgentBriefOmission, usize)> = Vec::new();
    let mut named_groups: Vec<(AgentBriefOmission, String)> = Vec::new();
    let normalized_working_set = NormalizedAgentBriefWorkingSet::new(working_set);
    for entry in classified {
        let Some(why_now) = why_now_for(entry, &normalized_working_set) else {
            continue;
        };
        matched_working_set = true;
        if let Some(omission) = AgentBriefOmission::for_entry(entry, policy) {
            omitted_by_policy += 1;
            withheld_changed_gaps.extend(AgentBriefWithheldChangedGap::for_omission(
                entry,
                &normalized_working_set,
                omission,
            ));
            if omission.is_static_limited() {
                omitted_static_limited += 1;
                unjudged_lines.insert(seam_line_key(&entry.seam));
            }
            omitted_strongly_gripped += usize::from(omission.is_strongly_gripped());
            count_unresolved_owner(&mut omitted_unresolved_owners, entry, omission);
            // A large diff can match thousands of hidden seams; name
            // the first few and count the rest per reason.
            if named_omissions < AGENT_BRIEF_MAX_NAMED_OMISSIONS {
                named_omissions += 1;
                named_groups.push((
                    omission,
                    format!(
                        "{} at {}:{}",
                        entry.seam.id().as_str(),
                        display_path(entry.seam.file()),
                        entry.seam.display_line()
                    ),
                ));
            } else if let Some((_, count)) = more_omissions
                .iter_mut()
                .find(|(seen, _)| *seen == omission)
            {
                *count += 1;
            } else {
                more_omissions.push((omission, 1));
            }
            continue;
        }
        candidates.push(selected(entry, why_now));
    }
    warnings.extend(grouped_omission_warnings(named_groups));
    warnings.extend(
        more_omissions
            .into_iter()
            .map(|(omission, count)| omission.more(count)),
    );

    sort_withheld_changed_gaps(&mut withheld_changed_gaps);
    AgentBriefCandidateSelection {
        candidates,
        allow_fallback: !matched_working_set,
        omitted_by_policy,
        withheld_changed_gaps,
        omitted_static_limited,
        omitted_strongly_gripped,
        unjudged_lines,
        omitted_unresolved_owners,
    }
}

/// The `owners` whose `fn` line the diff added: a new, renamed or moved
/// function. All of them when owner spans were not resolved.
fn new_owners(
    working_set: &AgentBriefResolvedWorkingSet,
    owners: &BTreeMap<String, usize>,
) -> BTreeSet<String> {
    let attributed = working_set.edited_function_headers.is_some();
    let added = working_set
        .enclosing_owners
        .iter()
        .filter(|owner| {
            owner
                .owner_lines
                .is_none_or(|(start, _)| start == owner.line)
        })
        .map(|owner| owner.owner.as_str())
        .collect::<BTreeSet<_>>();
    owners
        .keys()
        .filter(|owner| !attributed || added.contains(owner.as_str()))
        .cloned()
        .collect()
}

/// Counts a policy omission under its owner function, unless the seam was
/// evaluated and found strongly gripped.
fn count_unresolved_owner(
    owners: &mut BTreeMap<String, usize>,
    entry: &ClassifiedSeam,
    omission: AgentBriefOmission,
) {
    if !omission.is_strongly_gripped() {
        *owners.entry(entry.seam.owner().to_string()).or_default() += 1;
    }
}

fn seam_line_key(seam: &RepoSeam) -> (String, usize) {
    (normalized_path(seam.file()), seam.display_line())
}

fn explicit_seam_candidate<'a>(
    classified: &'a [ClassifiedSeam],
    seam_id: &str,
    policy: AgentBriefPolicy<'_>,
    warnings: &mut Vec<String>,
) -> Vec<AgentBriefSelectedSeam<'a>> {
    let Some(entry) = classified
        .iter()
        .find(|entry| entry.seam.id().as_str() == seam_id)
    else {
        warnings.push(format!("requested seam_id {seam_id} was not found"));
        return Vec::new();
    };

    if let Some(reason) = agent_brief_omission_reason(entry, policy) {
        warnings.push(format!("requested seam_id {seam_id} {reason}"));
        return Vec::new();
    }

    vec![selected(
        entry,
        AgentBriefWhyNow {
            reason: AgentBriefWhyNowReason::ExplicitSeamId,
            confidence: AgentBriefWhyNowConfidence::High,
            evidence: format!("caller requested seam_id {seam_id}"),
        },
    )]
}

fn fallback_candidates<'a>(
    classified: &'a [ClassifiedSeam],
    policy: AgentBriefPolicy<'_>,
) -> Vec<AgentBriefSelectedSeam<'a>> {
    classified
        .iter()
        .filter(|entry| agent_brief_omission_reason(entry, policy).is_none())
        .map(|entry| {
            selected(
                entry,
                AgentBriefWhyNow {
                    reason: AgentBriefWhyNowReason::RepoActionableFallback,
                    confidence: AgentBriefWhyNowConfidence::Low,
                    evidence: "no working-set seam matched; selected a repo-actionable seam"
                        .to_string(),
                },
            )
        })
        .collect()
}

/// The seams a working set can select at the changed-line and
/// changed-owner why-now priorities, decided from the seam alone.
///
/// Only a seam on a changed line or inside a changed owner can sort at
/// those two priorities; every other match (related tests, same file)
/// sorts after them. So when these seams alone supply the requested
/// number of selectable seams, selection over any larger scope returns
/// the same top seams, and a caller may skip evidence for the rest.
pub(crate) struct AgentBriefChangedScope<'a> {
    working_set: NormalizedAgentBriefWorkingSet<'a>,
    explicit_seam: bool,
}

impl<'a> AgentBriefChangedScope<'a> {
    pub(crate) fn new(working_set: &'a AgentBriefResolvedWorkingSet) -> Self {
        Self {
            working_set: NormalizedAgentBriefWorkingSet::new(working_set),
            explicit_seam: working_set.seam_id.is_some(),
        }
    }

    pub(crate) fn contains(&self, seam: &RepoSeam) -> bool {
        matching_changed_line(seam, &self.working_set).is_some()
            || matching_changed_owner(seam, &self.working_set).is_some()
            || matching_enclosing_outer_changed_owner(seam, &self.working_set).is_some()
    }

    /// True when a test whose header is `start_line` in `file` could raise
    /// a related-test why-now for a seam it relates to: a changed line on
    /// its header or in its assertion window, or the file-level route
    /// (`matching_related_test_file`). A seam can match a related-test
    /// why-now only through such a test, so a caller may restrict relation
    /// lookups to them (#12940).
    pub(crate) fn related_test_can_raise_why_now(&self, file: &Path, start_line: usize) -> bool {
        let file = normalized_path(file);
        let on_changed_line = self
            .working_set
            .changed_lines
            .iter()
            .any(|(line_file, line)| {
                *line_file == file
                    && line
                        .line
                        .checked_sub(start_line)
                        .is_some_and(|distance| distance <= RELATED_TEST_ASSERTION_WINDOW_LINES)
            });
        on_changed_line || self.working_set.file_route_credits(&file, start_line)
    }

    /// False when the file-level related-test route is fully closed, so a
    /// caller needs no relation pool when no changed line reaches a test.
    /// `None` edit attribution leaves the legacy any-test route open, which
    /// a pool cannot bound cheaply, so callers keep every seam then.
    pub(crate) fn knows_edited_tests(&self) -> bool {
        self.working_set.edited_test_headers.is_some()
    }

    /// False only for a seam that cannot match any non-fallback why-now: not
    /// on a changed line or in a changed owner, not in a working-set file, and
    /// (`may_relate_to_why_now_test` false) related to no test that
    /// `related_test_can_raise_why_now` admits. Such a seam is discarded once
    /// any scoped match exists, so its evidence is never needed.
    pub(crate) fn can_match_non_fallback(
        &self,
        seam: &RepoSeam,
        may_relate_to_why_now_test: bool,
    ) -> bool {
        may_relate_to_why_now_test
            || self.contains(seam)
            || self
                .working_set
                .files
                .contains(&normalized_path(seam.file()))
    }

    /// True when `classified` holds at least the requested number of
    /// selectable seams at the changed-line or changed-owner priority.
    /// An explicit seam id selects by id, so it never qualifies.
    pub(crate) fn fills_selection<'entry>(
        &self,
        classified: impl IntoIterator<Item = &'entry ClassifiedSeam>,
        requested_max: usize,
        policy: AgentBriefPolicy<'_>,
    ) -> bool {
        if self.explicit_seam {
            return false;
        }
        let needed = normalize_requested_max(requested_max);
        classified
            .into_iter()
            .filter(|entry| agent_brief_omission_reason(entry, policy).is_none())
            .filter(|entry| {
                why_now_for(entry, &self.working_set).is_some_and(|why_now| {
                    matches!(
                        why_now.reason,
                        AgentBriefWhyNowReason::ChangedLineIntersectsSeam
                            | AgentBriefWhyNowReason::ChangedOwnerFunction
                    )
                })
            })
            .nth(needed.saturating_sub(1))
            .is_some()
    }
}

struct NormalizedAgentBriefWorkingSet<'a> {
    changed_lines: Vec<(String, &'a AgentBriefLine)>,
    changed_owners: Vec<(String, &'a AgentBriefChangedOwner)>,
    /// Enclosing owners whose span contains a changed line but that are not
    /// the innermost changed owner for any line (#21632).
    enclosing_outer_owners: Vec<(String, &'a AgentBriefChangedOwner)>,
    files: Vec<String>,
    edited_test_headers: Option<BTreeSet<(String, usize)>>,
}

impl NormalizedAgentBriefWorkingSet<'_> {
    /// Whether the file-level related-test route credits the test whose
    /// header is `start_line` in `file` (already normalized). The file must
    /// be in the working set. When the diff changed lines in that file and
    /// edit attribution is known, only a test the diff edited counts: an
    /// untouched test that happens to share a file with an edit is not a
    /// reason to look at a seam now (#12940).
    fn file_route_credits(&self, file: &str, start_line: usize) -> bool {
        if !self.files.iter().any(|candidate| candidate == file) {
            return false;
        }
        let Some(edited) = &self.edited_test_headers else {
            return true;
        };
        let file_has_changed_lines = self
            .changed_lines
            .iter()
            .any(|(line_file, _)| line_file == file);
        !file_has_changed_lines || edited.contains(&(file.to_string(), start_line))
    }
}

impl<'a> NormalizedAgentBriefWorkingSet<'a> {
    fn new(working_set: &'a AgentBriefResolvedWorkingSet) -> Self {
        let changed_lines = working_set
            .changed_lines
            .iter()
            .map(|line| (normalized_path(&line.file), line))
            .collect();
        let files = working_set
            .files
            .iter()
            .map(|file| normalized_path(file))
            .collect();
        let changed_owners: Vec<(String, &'a AgentBriefChangedOwner)> = working_set
            .changed_owners
            .iter()
            .map(|owner| (normalized_path(&owner.file), owner))
            .collect();
        let enclosing_outer_owners = working_set
            .enclosing_owners
            .iter()
            .filter(|enclosing| {
                let enclosing_file = normalized_path(&enclosing.file);
                !is_test_like_path(&enclosing.file)
                    && !changed_owners.iter().any(|(owner_file, owner)| {
                        owner_file == &enclosing_file && owner.owner == enclosing.owner
                    })
            })
            .map(|owner| (normalized_path(&owner.file), owner))
            .collect();
        let edited_test_headers = working_set.edited_function_headers.as_ref().map(|headers| {
            headers
                .iter()
                .map(|header| (normalized_path(&header.file), header.line))
                .collect()
        });

        Self {
            changed_lines,
            changed_owners,
            enclosing_outer_owners,
            files,
            edited_test_headers,
        }
    }
}

fn why_now_for(
    entry: &ClassifiedSeam,
    working_set: &NormalizedAgentBriefWorkingSet<'_>,
) -> Option<AgentBriefWhyNow> {
    if let Some(line) = matching_changed_line(&entry.seam, working_set) {
        return Some(AgentBriefWhyNow {
            reason: AgentBriefWhyNowReason::ChangedLineIntersectsSeam,
            confidence: AgentBriefWhyNowConfidence::High,
            evidence: format!("changed line {} intersects the seam origin", line.line),
        });
    }

    if let Some((test, line)) = matching_related_test_exact_line(entry, working_set) {
        return Some(AgentBriefWhyNow {
            reason: AgentBriefWhyNowReason::ChangedTestForRelatedSeam,
            confidence: AgentBriefWhyNowConfidence::High,
            evidence: format!(
                "changed line {} intersects related test {} at {}:{}",
                line.line,
                test.test_name,
                display_path(&test.file),
                test.line
            ),
        });
    }

    if let Some(owner) = matching_changed_owner(&entry.seam, working_set) {
        return Some(AgentBriefWhyNow {
            reason: AgentBriefWhyNowReason::ChangedOwnerFunction,
            confidence: AgentBriefWhyNowConfidence::High,
            evidence: format!(
                "changed line {} is inside owner {}",
                owner.line, owner.owner
            ),
        });
    }

    if let Some((test, line)) = matching_related_test_assertion_line(entry, working_set) {
        return Some(AgentBriefWhyNow {
            reason: AgentBriefWhyNowReason::ChangedAssertionNearRelatedTest,
            confidence: AgentBriefWhyNowConfidence::Medium,
            evidence: format!(
                "changed line {} is near related test {} at {}:{}",
                line.line,
                test.test_name,
                display_path(&test.file),
                test.line
            ),
        });
    }

    if let Some(test) = matching_related_test_file(entry, working_set) {
        return Some(AgentBriefWhyNow {
            reason: AgentBriefWhyNowReason::ChangedTestForRelatedSeam,
            confidence: AgentBriefWhyNowConfidence::Medium,
            evidence: format!(
                "working set includes related test {} at {}:{}",
                test.test_name,
                display_path(&test.file),
                test.line
            ),
        });
    }

    let seam_file = normalized_path(entry.seam.file());
    if working_set.files.iter().any(|file| file == &seam_file) {
        return Some(AgentBriefWhyNow {
            reason: AgentBriefWhyNowReason::SameFileSeam,
            confidence: AgentBriefWhyNowConfidence::Medium,
            evidence: format!("working set includes {}", display_path(entry.seam.file())),
        });
    }

    None
}

fn matching_changed_line<'a>(
    seam: &RepoSeam,
    working_set: &'a NormalizedAgentBriefWorkingSet<'a>,
) -> Option<&'a AgentBriefLine> {
    let seam_file = normalized_path(seam.file());
    working_set
        .changed_lines
        .iter()
        .find_map(|(line_file, line)| {
            (line_file == &seam_file && line.line == seam.display_line()).then_some(*line)
        })
}

fn matching_changed_owner<'a>(
    seam: &RepoSeam,
    working_set: &'a NormalizedAgentBriefWorkingSet<'a>,
) -> Option<&'a AgentBriefChangedOwner> {
    let seam_file = normalized_path(seam.file());
    working_set
        .changed_owners
        .iter()
        .find_map(|(owner_file, owner)| {
            (owner_file == &seam_file && owner.owner == seam.owner()).then_some(*owner)
        })
}

fn matching_enclosing_outer_changed_owner<'a>(
    seam: &RepoSeam,
    working_set: &'a NormalizedAgentBriefWorkingSet<'a>,
) -> Option<&'a AgentBriefChangedOwner> {
    let seam_file = normalized_path(seam.file());
    working_set
        .enclosing_outer_owners
        .iter()
        .find_map(|(owner_file, owner)| {
            (owner_file == &seam_file && owner.owner == seam.owner()).then_some(*owner)
        })
}

fn matching_related_test_exact_line<'a>(
    entry: &'a ClassifiedSeam,
    working_set: &'a NormalizedAgentBriefWorkingSet<'a>,
) -> Option<(&'a RelatedTestGrip, &'a AgentBriefLine)> {
    matching_related_test_line(entry, working_set, |test, line| line.line == test.line)
}

fn matching_related_test_assertion_line<'a>(
    entry: &'a ClassifiedSeam,
    working_set: &'a NormalizedAgentBriefWorkingSet<'a>,
) -> Option<(&'a RelatedTestGrip, &'a AgentBriefLine)> {
    matching_related_test_line(entry, working_set, |test, line| {
        line.line > test.line
            && line
                .line
                .checked_sub(test.line)
                .is_some_and(|distance| distance <= RELATED_TEST_ASSERTION_WINDOW_LINES)
    })
}

fn matching_related_test_line<'a>(
    entry: &'a ClassifiedSeam,
    working_set: &'a NormalizedAgentBriefWorkingSet<'a>,
    matches_line: impl Fn(&RelatedTestGrip, &AgentBriefLine) -> bool,
) -> Option<(&'a RelatedTestGrip, &'a AgentBriefLine)> {
    if entry.evidence.related_tests.is_empty() {
        return None;
    }

    entry.evidence.related_tests.iter().find_map(|test| {
        if !related_test_counts_for_why_now(test.relation_reason) {
            return None;
        }
        let test_file = normalized_path(&test.file);
        working_set
            .changed_lines
            .iter()
            .find_map(|(line_file, line)| {
                (line_file == &test_file && matches_line(test, line))
                    .then_some((test.as_ref(), *line))
            })
    })
}

fn matching_related_test_file<'a>(
    entry: &'a ClassifiedSeam,
    working_set: &NormalizedAgentBriefWorkingSet<'_>,
) -> Option<&'a RelatedTestGrip> {
    if entry.evidence.related_tests.is_empty() {
        return None;
    }

    entry
        .evidence
        .related_tests
        .iter()
        .find(|test| {
            related_test_counts_for_why_now(test.relation_reason)
                && working_set.file_route_credits(&normalized_path(&test.file), test.line)
        })
        .map(Arc::as_ref)
}

/// Whether a related test's relation can raise a related-test why-now. A
/// proximity-only relation (same test file, same module directory, token
/// substring) ties no changed test to the seam's behavior: on a large
/// module one edited test is "related" to every seam beside it, which
/// turned review guidance into an evaluation of thousands of seams with no
/// better selection (#12940). Seams in an edited file keep `SameFileSeam`.
pub(crate) fn related_test_counts_for_why_now(
    reason: crate::analysis::test_grip_evidence::RelationReason,
) -> bool {
    !reason.is_proximity_only()
}

fn selected<'a>(seam: &'a ClassifiedSeam, why_now: AgentBriefWhyNow) -> AgentBriefSelectedSeam<'a> {
    AgentBriefSelectedSeam {
        seam,
        why_now,
        arm_result: None,
    }
}

fn compare_selected(
    left: &AgentBriefSelectedSeam<'_>,
    right: &AgentBriefSelectedSeam<'_>,
    policy: AgentBriefPolicy<'_>,
) -> Ordering {
    compare_selected_parts(left.seam, &left.why_now, right.seam, &right.why_now, policy)
}

fn compare_selected_parts(
    left: &ClassifiedSeam,
    left_why: &AgentBriefWhyNow,
    right: &ClassifiedSeam,
    right_why: &AgentBriefWhyNow,
    policy: AgentBriefPolicy<'_>,
) -> Ordering {
    why_now_sort_priority(left_why)
        .cmp(&why_now_sort_priority(right_why))
        .then_with(|| {
            severity_priority(policy.severity_for(left.class, left.seam.file())).cmp(
                &severity_priority(policy.severity_for(right.class, right.seam.file())),
            )
        })
        .then_with(|| grip_priority(left.class).cmp(&grip_priority(right.class)))
        .then_with(|| {
            best_relation_confidence_priority(left).cmp(&best_relation_confidence_priority(right))
        })
        .then_with(|| normalized_path(left.seam.file()).cmp(&normalized_path(right.seam.file())))
        .then_with(|| left.seam.display_line().cmp(&right.seam.display_line()))
        .then_with(|| {
            same_line_kind_priority(left.seam.kind())
                .cmp(&same_line_kind_priority(right.seam.kind()))
        })
        .then_with(|| left.seam.id().as_str().cmp(right.seam.id().as_str()))
}

/// #14702: on one changed `return Err(..)` line the analyzer emits both an
/// `error_variant` seam and a `return_value` seam. The error-variant seam names
/// the exact variant a test must pin, so it leads; without this tie-break the
/// seam-id hash decided, and an unresolved `return_value` seam could take the
/// top slot and push a concrete error-variant seam past the brief cap.
fn same_line_kind_priority(kind: SeamKind) -> u8 {
    match kind {
        SeamKind::ErrorVariant => 0,
        _ => 1,
    }
}

fn why_now_sort_priority(why_now: &AgentBriefWhyNow) -> u8 {
    match (why_now.reason, why_now.confidence) {
        (AgentBriefWhyNowReason::ExplicitSeamId, _) => 0,
        (AgentBriefWhyNowReason::ChangedLineIntersectsSeam, _) => 1,
        (AgentBriefWhyNowReason::ChangedOwnerFunction, _) => 2,
        (AgentBriefWhyNowReason::ChangedTestForRelatedSeam, AgentBriefWhyNowConfidence::High) => 3,
        (AgentBriefWhyNowReason::ChangedAssertionNearRelatedTest, _) => 4,
        (AgentBriefWhyNowReason::ChangedTestForRelatedSeam, _) => 5,
        (AgentBriefWhyNowReason::SameFileSeam, _) => 6,
        (AgentBriefWhyNowReason::RepoActionableFallback, _) => 7,
    }
}

fn grip_priority(class: SeamGripClass) -> u8 {
    match class {
        SeamGripClass::WeaklyGripped => 0,
        SeamGripClass::Ungripped => 1,
        SeamGripClass::ReachableUnrevealed => 2,
        SeamGripClass::ActivationUnknown => 3,
        SeamGripClass::PropagationUnknown => 4,
        SeamGripClass::ObservationUnknown => 5,
        SeamGripClass::DiscriminationUnknown => 6,
        SeamGripClass::Opaque => 7,
        SeamGripClass::StronglyGripped => 8,
        SeamGripClass::Intentional => 9,
        SeamGripClass::Suppressed => 10,
    }
}

fn severity_priority(severity: ConfigSeverity) -> u8 {
    match severity {
        ConfigSeverity::Warning => 0,
        ConfigSeverity::Info => 1,
        ConfigSeverity::Note => 2,
        ConfigSeverity::Off => 3,
    }
}

fn best_relation_confidence_priority(entry: &ClassifiedSeam) -> u8 {
    entry
        .evidence
        .related_tests
        .iter()
        .map(|test| relation_confidence_priority(test.relation_confidence))
        .min()
        .unwrap_or(4)
}

fn relation_confidence_priority(confidence: RelationConfidence) -> u8 {
    match confidence {
        RelationConfidence::High => 0,
        RelationConfidence::Medium => 1,
        RelationConfidence::Low => 2,
        RelationConfidence::Opaque => 3,
    }
}

/// Whether the brief may select this class as a repair target: gap classes
/// only. A static limitation (`SeamGripClass::is_static_limitation`: opaque
/// and the four `*_unknown` classes) names evidence the analyzer could not
/// establish, so selecting it would send the agent to repair a gap that may
/// not exist; pilot withholds the same classes from its ranking (#5497,
/// #6775). Gap-class seams that [`is_static_limited`] marks as static
/// limitations are omitted for the same reason. Omitted seams are named in
/// warnings, never silently dropped (`AgentBriefOmission`).
fn is_agent_actionable(entry: &ClassifiedSeam) -> bool {
    entry.class.is_headline_eligible()
        && !entry.class.is_static_limitation()
        && !crate::output::evidence_record::is_static_limited(entry)
}

/// Whether an explicitly named seam renders an agent result (packet,
/// card): headline-eligible classes plus `Opaque`. Static limitations in
/// that set render `inspect_static_limitation` packets. This is packet
/// visibility, not repair-target selection: the brief selects gap classes
/// only (`is_agent_actionable`), but an explicitly requested
/// static-limitation seam still deserves its inspection packet (#6775).
fn is_agent_result_visible(class: SeamGripClass) -> bool {
    class.is_headline_eligible() || matches!(class, SeamGripClass::Opaque)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AgentBriefOmission {
    ConfiguredOff(SeamGripClass),
    NotActionable(SeamGripClass),
    /// A gap-class seam whose evidence stages are opaque or unknown
    /// ([`is_static_limited`]); the class alone would read as a repairable gap.
    EvidenceLimited(SeamGripClass),
    /// A producer-named panic limit can retain concrete stage states.
    PanicOutcomeUnresolved(SeamGripClass),
    /// An owner-bound field snapshot may have an unread expectation or setup.
    FrameworkOracleUnresolved(SeamGripClass),
}

impl AgentBriefOmission {
    /// The seam was withheld because ripr could not judge it, as opposed to
    /// configured off or simply not a gap. That covers a gap class with
    /// limited evidence and a class that is itself a static limitation
    /// (`*_unknown`, `opaque`), which `for_entry` reports as not actionable.
    fn is_static_limited(self) -> bool {
        match self {
            Self::EvidenceLimited(_)
            | Self::PanicOutcomeUnresolved(_)
            | Self::FrameworkOracleUnresolved(_) => true,
            Self::NotActionable(class) => class.is_static_limitation(),
            Self::ConfiguredOff(_) => false,
        }
    }

    /// The seam was withheld because it is strongly gripped: evaluated, with
    /// a discriminating test, whether configured off or merely not a gap.
    fn is_strongly_gripped(self) -> bool {
        matches!(
            self,
            Self::ConfiguredOff(SeamGripClass::StronglyGripped)
                | Self::NotActionable(SeamGripClass::StronglyGripped)
        )
    }

    fn for_entry(entry: &ClassifiedSeam, policy: AgentBriefPolicy<'_>) -> Option<Self> {
        if matches!(
            policy.severity_for(entry.class, entry.seam.file()),
            ConfigSeverity::Off
        ) {
            return Some(Self::ConfiguredOff(entry.class));
        }
        if !is_agent_actionable(entry) {
            if entry.class.is_headline_eligible()
                && !entry.class.is_static_limitation()
                && crate::output::evidence_record::is_static_limited(entry)
            {
                if entry
                    .evidence
                    .names_static_limit(crate::domain::StaticLimitKind::RustPanicOutcomeUnresolved)
                {
                    return Some(Self::PanicOutcomeUnresolved(entry.class));
                }
                if entry.evidence.names_static_limit(
                    crate::domain::StaticLimitKind::RustFrameworkOracleUnresolved,
                ) {
                    return Some(Self::FrameworkOracleUnresolved(entry.class));
                }
                return Some(Self::EvidenceLimited(entry.class));
            }
            return Some(Self::NotActionable(entry.class));
        }
        None
    }

    /// Predicate for one named seam: "seam X at f:l <reason>".
    fn reason(self) -> String {
        match self {
            Self::ConfiguredOff(class) => format!(
                "is configured off for {} seams and is not included in agent brief results",
                class.as_str()
            ),
            Self::NotActionable(class) => format!(
                "is {} and is not included in agent brief results",
                class.as_str()
            ),
            Self::EvidenceLimited(class) => format!(
                "is {} but its evidence is opaque or unknown at a stage, so it is a static limitation and is not included in agent brief results",
                class.as_str()
            ),
            Self::PanicOutcomeUnresolved(class) => format!(
                "is {} but ripr cannot tell whether the changed code causes the expected panic, so it is a static limitation and is not included in agent brief results",
                class.as_str()
            ),
            Self::FrameworkOracleUnresolved(class) => format!(
                "is {} but ripr cannot tell whether the framework oracle notices the changed field, so it is a static limitation and is not included in agent brief results",
                class.as_str()
            ),
        }
    }

    /// Predicate shared by several named seams: "seams X at f:l, Y at f:l <reason>".
    fn plural_reason(self) -> String {
        match self {
            Self::ConfiguredOff(class) => format!(
                "are configured off for {} seams and are not included in agent brief results",
                class.as_str()
            ),
            Self::NotActionable(class) => format!(
                "are {} and are not included in agent brief results",
                class.as_str()
            ),
            Self::EvidenceLimited(class) => format!(
                "are {} but their evidence is opaque or unknown at a stage, so they are static limitations and are not included in agent brief results",
                class.as_str()
            ),
            Self::PanicOutcomeUnresolved(class) => format!(
                "are {} but ripr cannot tell whether the changed code causes the expected panic, so they are static limitations and are not included in agent brief results",
                class.as_str()
            ),
            Self::FrameworkOracleUnresolved(class) => format!(
                "are {} but ripr cannot tell whether the framework oracle notices the changed field, so they are static limitations and are not included in agent brief results",
                class.as_str()
            ),
        }
    }

    /// Count line for omitted seams past the per-seam warning bound.
    fn more(self, count: usize) -> String {
        let (noun, verb) = if count == 1 {
            ("seam", "is")
        } else {
            ("seams", "are")
        };
        match self {
            Self::ConfiguredOff(class) => format!(
                "{count} more matching {noun} {verb} configured off for {} seams and not \
                 included in agent brief results",
                class.as_str()
            ),
            Self::NotActionable(class) => format!(
                "{count} more matching {noun} {verb} {} and not included in agent brief results",
                class.as_str()
            ),
            Self::EvidenceLimited(class) => format!(
                "{count} more matching {noun} {verb} {} with opaque or unknown evidence (static limitations) and not included in agent brief results",
                class.as_str()
            ),
            Self::PanicOutcomeUnresolved(class) => format!(
                "{count} more matching {noun} {verb} {} with unresolved expected panic outcomes (static limitations) and not included in agent brief results",
                class.as_str()
            ),
            Self::FrameworkOracleUnresolved(class) => format!(
                "{count} more matching {noun} {verb} {} with unresolved framework field oracles (static limitations) and not included in agent brief results",
                class.as_str()
            ),
        }
    }
}

/// Seams sharing one omission reason state its sentence once: a single seam
/// reads "seam X at f:l is ...", several read "seams X at f:l, Y at f:l are
/// ..." (#13673: the repeated sentence dominated brief warnings).
fn grouped_omission_warnings(
    named: impl IntoIterator<Item = (AgentBriefOmission, String)>,
) -> Vec<String> {
    let mut groups: Vec<(AgentBriefOmission, Vec<String>)> = Vec::new();
    for (omission, name) in named {
        if let Some((_, names)) = groups.iter_mut().find(|(seen, _)| *seen == omission) {
            names.push(name);
        } else {
            groups.push((omission, vec![name]));
        }
    }
    groups
        .into_iter()
        .map(|(omission, names)| match names.as_slice() {
            [only] => format!("seam {only} {}", omission.reason()),
            _ => format!("seams {} {}", names.join(", "), omission.plural_reason()),
        })
        .collect()
}

/// Whether the brief withholds this seam, and with it the before phase that
/// selects through the brief (#14084). The repair start gate asks this so no
/// surface offers a start the before phase refuses.
pub(crate) fn agent_brief_withholds(entry: &ClassifiedSeam, policy: AgentBriefPolicy<'_>) -> bool {
    AgentBriefOmission::for_entry(entry, policy).is_some()
}

fn agent_brief_omission_reason(
    entry: &ClassifiedSeam,
    policy: AgentBriefPolicy<'_>,
) -> Option<String> {
    AgentBriefOmission::for_entry(entry, policy).map(AgentBriefOmission::reason)
}

fn files_from_changed_lines(changed_lines: &[AgentBriefLine]) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = Vec::new();
    for line in changed_lines {
        if !files.iter().any(|file| same_file(file, &line.file)) {
            files.push(line.file.clone());
        }
    }
    files
}

fn same_file(left: &Path, right: &Path) -> bool {
    normalized_path(left) == normalized_path(right)
}

fn normalized_path(path: &Path) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    normalized
        .strip_prefix("./")
        .unwrap_or(&normalized)
        .to_string()
}

fn display_path(path: &Path) -> String {
    normalized_path(path)
}

#[cfg(test)]
mod enclosing_outer_first_stage_tests;
#[cfg(test)]
mod tests;
