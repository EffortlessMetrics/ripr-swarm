//! The current change, as pilot sees it.
//!
//! Pilot ranks seams across the disclosed repository scope. A developer who
//! just ran `ripr check` on a branch reads pilot's top recommendation as the next step
//! for that change, so pilot names whether the recommendation is part of it
//! and ranks seams on changed lines first. The diff itself comes from the
//! shared diff loaders (selected in the pilot CLI adapter: base against the
//! working tree when it has uncommitted tracked changes, else
//! `<base>...HEAD`); this module only maps its changed new-side lines onto
//! seams.

use crate::analysis::{
    ClassifiedChangeReport, ClassifiedSeam, DiffOnlySource, RepoSeam, SeamLimitInfo,
};
use crate::analysis_outcome::AnalysisLimitation;
use crate::output::path::display_path;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// One producer limitation on the current change's package scope. The typed
/// limitation stays the producer-owned fact; `recovery_root` is the verified
/// corrected root when one can be established. Consumers build commands from
/// that path through the shared quoting owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PilotScopeLimitation {
    pub(crate) limitation: AnalysisLimitation,
    pub(crate) recovery_root: Option<PathBuf>,
}

impl PilotScopeLimitation {
    pub(crate) fn recovery_command(&self) -> Option<String> {
        self.recovery_root.as_ref().map(|root| {
            crate::app::agent_status::pilot_select_command(
                &crate::agent::loop_commands::root_path_display(root),
            )
        })
    }
}

/// What pilot knows about the current change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PilotCurrentChange {
    /// The current-change diff is non-empty.
    Changed {
        root: Box<Path>,
        /// The base the diff was taken against, when the loader reported one.
        base: Option<String>,
        /// Root-relative path (slash separated) to changed new-side lines.
        lines: BTreeMap<String, BTreeSet<usize>>,
        /// The diff was taken against the live working tree, so `ripr check`
        /// sees it only with `--worktree`; its default reads committed
        /// history (RIPR-SPEC-0112).
        working_tree: bool,
        /// The analyzed seams on changed lines, counted before the pilot
        /// budget cut, which drops the ones pilot cannot recommend.
        seams: ChangeSeams,
        /// Changed files diff analysis covers but the repo inventory leaves
        /// out by design (build scripts, `xtask/`, roots outside `src`),
        /// root-relative and slash separated (#6944).
        diff_only: Box<[(String, DiffOnlySource)]>,
        /// Untracked routed Rust files pilot does not rank (#21746).
        untracked_diff_only: Box<[(String, DiffOnlySource)]>,
        /// The changed-file diff-only lookup missed pilot's deadline (#21746).
        diff_only_lookup_unconfirmed: bool,
        /// Shared source-admission observation for the changed Rust files,
        /// independent of whether supplemental classification ran or succeeded.
        /// Absent when no source-admission observation was requested.
        absent_file_limitations: Option<Vec<AnalysisLimitation>>,
        /// The change classification's own pass-wide limitations (#13340): the
        /// one `producer_failure` when its evidence warm failed and every
        /// classified seam carries the opaque stand-in. Kept apart from
        /// `absent_file_limitations`: it is not an absent file. Empty for a
        /// healthy classification, and when none ran.
        evidence_limitations: Vec<AnalysisLimitation>,
        /// Package/dependency scope limitations for the diff-first change
        /// analysis. Empty when the reverse-dependency producer covers the
        /// selected root or the mode does not use that scope expansion.
        scope_limitations: Vec<PilotScopeLimitation>,
    },
    /// The default diff loaded and is empty: there is no current change.
    /// `working_tree` still records the diff source, which `ripr check` picks
    /// from tracked dirtiness rather than diff emptiness: an edit that
    /// restores the merge base leaves the working-tree diff empty while
    /// committed history differs (#10681).
    NoChange {
        base: Option<String>,
        working_tree: bool,
        /// Untracked build scripts and `xtask/` paths (#21746).
        untracked_diff_only: Box<[(String, DiffOnlySource)]>,
    },
    /// The default diff could not be loaded (not a Git work tree, no default
    /// base, git failed). Pilot keeps its repo-wide ranking; this is not
    /// evidence that nothing changed. `reason` is a short fixed phrase.
    Unavailable { reason: &'static str },
}

impl PilotCurrentChange {
    /// Build from the default diff loader's result. A load failure never
    /// fails pilot; it is recorded as [`PilotCurrentChange::Unavailable`]
    /// with the caller's short reason.
    pub(crate) fn from_diff_load(
        root: &Path,
        loaded: Result<(String, Option<String>), &'static str>,
    ) -> Self {
        match loaded {
            Ok((text, base)) => Self::from_diff_text(root, base, &text),
            Err(reason) => Self::Unavailable { reason },
        }
    }

    /// Why the change could not be loaded, when it could not.
    pub(crate) fn unavailable_reason(&self) -> Option<&'static str> {
        match self {
            Self::Unavailable { reason } => Some(reason),
            Self::Changed { .. } | Self::NoChange { .. } => None,
        }
    }

    /// Build from unified diff text taken relative to `root`.
    pub(crate) fn from_diff_text(root: &Path, base: Option<String>, text: &str) -> Self {
        if text.trim().is_empty() {
            return Self::NoChange {
                base,
                working_tree: false,
                untracked_diff_only: Box::new([]),
            };
        }
        let mut lines: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
        for file in &crate::analysis::parse_unified_diff(text) {
            // The same reading of the diff as `ripr check`: an edited
            // function's unchanged end is no change (#16230).
            let file = crate::analysis::realign_function_ends_in_tree(root, file);
            let entry = lines.entry(normalized(&file.path)).or_default();
            // Added lines name themselves; a removal is anchored at the
            // new-side position where the removed text used to be.
            entry.extend(file.added_lines.iter().map(|line| line.new_side_line));
            entry.extend(file.removed_lines.iter().map(|line| line.new_side_line));
        }
        Self::Changed {
            root: Box::from(root),
            base,
            lines,
            working_tree: false,
            seams: ChangeSeams::default(),
            diff_only: Box::new([]),
            untracked_diff_only: Box::new([]),
            diff_only_lookup_unconfirmed: false,
            absent_file_limitations: None,
            evidence_limitations: Vec::new(),
            scope_limitations: Vec::new(),
        }
    }

    /// Count the analyzed seams on changed lines before the pilot budget
    /// cut. Without this, a change whose seams pilot withholds reads as a
    /// change with no seams at all (#5309).
    pub(crate) fn with_seams_counted(
        mut self,
        classified: &[ClassifiedSeam],
        inventory_limit: Option<&SeamLimitInfo>,
    ) -> Self {
        let mut counted = ChangeSeams {
            unanalyzed: inventory_limit
                .map(|limit| (limit.analyzed, limit.total))
                .filter(|(analyzed, total)| analyzed < total),
            ..ChangeSeams::default()
        };
        for entry in classified.iter().filter(|entry| self.touches(entry)) {
            counted.touched = counted.touched.saturating_add(1);
            if super::ranking::counts_as_withheld_static_limitation(entry) {
                counted.withheld = counted.withheld.saturating_add(1);
            }
        }
        if let Self::Changed { seams, .. } = &mut self {
            *seams = counted;
        }
        self
    }

    /// Record how many gripped seams on the change `ripr check` reads as a
    /// gap or a limit (#15278); `None` when check could not confirm its
    /// reading. No effect without a change.
    pub(crate) fn with_check_reads_open(mut self, count: Option<usize>) -> Self {
        if let Self::Changed { seams, .. } = &mut self {
            seams.check_reads_open = count.unwrap_or(0);
            seams.check_unconfirmed = count.is_none();
        }
        self
    }

    /// Record how many withheld seams on the change `ripr check` reads as a
    /// gap (#16230). No effect without a change.
    pub(crate) fn with_check_reads_withheld_gap(mut self, count: usize) -> Self {
        if let Self::Changed { seams, .. } = &mut self {
            seams.check_reads_withheld_gap = count;
        }
        self
    }

    /// Whether the seam is on the change and pilot withholds it from the
    /// ranking as a static limitation.
    pub(crate) fn touches_withheld(&self, entry: &ClassifiedSeam) -> bool {
        super::ranking::counts_as_withheld_static_limitation(entry) && self.touches(entry)
    }

    /// The change's Rust files, root-relative, for classifying the change on
    /// its own when the inventory seam limit cut it (#6943). Empty without a
    /// change.
    pub(crate) fn changed_rust_files(&self) -> Vec<PathBuf> {
        self.changed_files()
            .into_iter()
            .filter(|path| path.extension().is_some_and(|extension| extension == "rs"))
            .collect()
    }

    /// All decoded diff paths, including non-Rust vendor checksum markers.
    pub(crate) fn changed_files(&self) -> Vec<PathBuf> {
        let Self::Changed { lines, .. } = self else {
            return Vec::new();
        };
        // Keys are stable path text (`%` escapes); the inventory compares
        // raw path bytes, so decode them back to the on-disk spelling.
        lines
            .keys()
            .map(|path| crate::analysis::decode_stable_path_text(path))
            .collect()
    }

    /// Fold the change's own classification (run when the inventory seam
    /// limit fired on a change with Rust files) into the ranked population:
    /// the cut seams on changed lines join `classified` and count as
    /// analyzed in `limit`. Returns how many were added and the limit the
    /// change's seam-limit caveat should cite: none after successful scoped
    /// classification (named absence replaces it for missing files), or when
    /// the change has no Rust file the limit could
    /// hide; the inventory's limit when the classification failed or never
    /// ran.
    pub(crate) fn fold_classified_change<'a>(
        &self,
        classified: &mut Vec<ClassifiedSeam>,
        limit: &'a mut Option<SeamLimitInfo>,
        change: Option<Result<ClassifiedChangeReport, String>>,
    ) -> ChangeClassification<'a> {
        match change {
            Some(Ok(scoped)) => {
                // A failed evidence warm gave every classified seam the opaque
                // stand-in (#13340), so the change was not actually analyzed:
                // the seam-limit caveat must stay and the cut seams do not
                // count as analyzed, exactly as when the classification failed.
                let evidence_failed = !scoped.evidence_limitations.is_empty();
                let added = self.add_cut_seams(classified, scoped.classified);
                if let Some(info) = limit.as_mut().filter(|_| !evidence_failed) {
                    info.analyzed = info.analyzed.saturating_add(added);
                    // Every seam the limit cut was on the change: nothing
                    // is left unanalyzed, so no limit applies.
                    if info.analyzed >= info.total {
                        *limit = None;
                    }
                }
                ChangeClassification {
                    added,
                    caveat_limit: if evidence_failed {
                        limit.as_ref()
                    } else {
                        None
                    },
                    absent_file_limitations: Some(scoped.absent_file_limitations),
                    evidence_limitations: scoped.evidence_limitations,
                    error: None,
                }
            }
            Some(Err(error)) => ChangeClassification {
                added: 0,
                caveat_limit: limit.as_ref(),
                absent_file_limitations: None,
                evidence_limitations: Vec::new(),
                error: Some(error),
            },
            None => ChangeClassification {
                added: 0,
                caveat_limit: limit
                    .as_ref()
                    .filter(|_| !self.is_changed() || !self.changed_rust_files().is_empty()),
                absent_file_limitations: None,
                evidence_limitations: Vec::new(),
                error: None,
            },
        }
    }

    /// Append the seams in `scoped` that sit on a changed line and are not
    /// already in `classified`, returning how many were added. Seams
    /// elsewhere in a changed file stay out, so the cut repo-wide population
    /// the rest of the ranking sees does not tilt toward the changed files.
    pub(crate) fn add_cut_seams(
        &self,
        classified: &mut Vec<ClassifiedSeam>,
        scoped: Vec<ClassifiedSeam>,
    ) -> usize {
        let known: std::collections::HashSet<_> = classified
            .iter()
            .map(|entry| entry.seam.id().clone())
            .collect();
        let before = classified.len();
        classified.extend(
            scoped
                .into_iter()
                .filter(|entry| self.touches(entry) && !known.contains(entry.seam.id())),
        );
        classified.len() - before
    }

    /// The analyzed seams on changed lines, when there is a change.
    pub(crate) fn seams(&self) -> Option<ChangeSeams> {
        match self {
            Self::Changed { seams, .. } => Some(*seams),
            Self::NoChange { .. } | Self::Unavailable { .. } => None,
        }
    }

    /// Mark a change whose diff came from the live working tree.
    pub(crate) fn with_working_tree(mut self, from_working_tree: bool) -> Self {
        match &mut self {
            Self::Changed { working_tree, .. } | Self::NoChange { working_tree, .. } => {
                *working_tree = from_working_tree;
            }
            Self::Unavailable { .. } => {}
        }
        self
    }

    /// Record the changed files only diff analysis covers (#6944).
    pub(crate) fn with_diff_only_files(mut self, files: Vec<(PathBuf, DiffOnlySource)>) -> Self {
        if let Self::Changed { diff_only, .. } = &mut self {
            let mapped = files
                .into_iter()
                .map(|(path, source)| (normalized(&path), source))
                .collect::<Vec<_>>();
            *diff_only = mapped.into_boxed_slice();
        }
        self
    }

    /// Record untracked build scripts and `xtask/` files (#21746).
    pub(crate) fn with_untracked_diff_only_files(
        mut self,
        files: Vec<(PathBuf, DiffOnlySource)>,
    ) -> Self {
        let mapped = files
            .into_iter()
            .map(|(path, source)| (normalized(&path), source))
            .collect::<Vec<_>>();
        let mapped = mapped.into_boxed_slice();
        match &mut self {
            Self::Changed {
                untracked_diff_only,
                ..
            }
            | Self::NoChange {
                untracked_diff_only,
                ..
            } => *untracked_diff_only = mapped,
            Self::Unavailable { .. } => {}
        }
        self
    }

    pub(crate) fn with_diff_only_lookup_unconfirmed(mut self, unconfirmed: bool) -> Self {
        if let Self::Changed {
            diff_only_lookup_unconfirmed,
            ..
        } = &mut self
        {
            *diff_only_lookup_unconfirmed = unconfirmed;
        }
        self
    }

    pub(crate) fn diff_only_lookup_unconfirmed(&self) -> bool {
        matches!(
            self,
            Self::Changed {
                diff_only_lookup_unconfirmed: true,
                ..
            }
        )
    }

    pub(crate) fn untracked_diff_only_files(&self) -> &[(String, DiffOnlySource)] {
        match self {
            Self::Changed {
                untracked_diff_only,
                ..
            }
            | Self::NoChange {
                untracked_diff_only,
                ..
            } => untracked_diff_only,
            Self::Unavailable { .. } => &[],
        }
    }

    /// Changed diff-only files plus any untracked ones not already named.
    pub(crate) fn diff_only_inspection_files(&self) -> Vec<(String, DiffOnlySource)> {
        let mut out = self.diff_only_files().to_vec();
        for (path, source) in self.untracked_diff_only_files() {
            if out.iter().all(|(listed, _)| listed != path) {
                out.push((path.clone(), *source));
            }
        }
        out
    }

    /// Replace the recorded source admission, including an empty recovery.
    pub(crate) fn with_absent_file_limitations(
        mut self,
        limitations: Option<Vec<AnalysisLimitation>>,
    ) -> Self {
        if let Self::Changed {
            absent_file_limitations,
            ..
        } = &mut self
        {
            *absent_file_limitations = limitations;
        }
        self
    }

    /// Record the change classification's pass-wide limitations (#13340).
    pub(crate) fn with_evidence_limitations(
        mut self,
        limitations: Vec<AnalysisLimitation>,
    ) -> Self {
        if let Self::Changed {
            evidence_limitations,
            ..
        } = &mut self
        {
            *evidence_limitations = limitations;
        }
        self
    }

    /// The change classification's pass-wide limitations; empty when healthy,
    /// when none ran, and without a change.
    pub(crate) fn evidence_limitations(&self) -> &[AnalysisLimitation] {
        match self {
            Self::Changed {
                evidence_limitations,
                ..
            } => evidence_limitations,
            Self::NoChange { .. } | Self::Unavailable { .. } => &[],
        }
    }

    /// Record package/dependency scope limitations for the change analysis.
    pub(crate) fn with_scope_limitations(mut self, limitations: Vec<PilotScopeLimitation>) -> Self {
        if let Self::Changed {
            scope_limitations, ..
        } = &mut self
        {
            *scope_limitations = limitations;
        }
        self
    }

    /// Package/dependency scope limitations; empty when the scope producer is
    /// complete, when that expansion is not in use, and without a change.
    pub(crate) fn scope_limitations(&self) -> &[PilotScopeLimitation] {
        match self {
            Self::Changed {
                scope_limitations, ..
            } => scope_limitations,
            Self::NoChange { .. } | Self::Unavailable { .. } => &[],
        }
    }

    /// Canonical absent-file disclosures, or no source-admission observation.
    pub(crate) fn absent_file_limitations(&self) -> Option<&[AnalysisLimitation]> {
        match self {
            Self::Changed {
                absent_file_limitations,
                ..
            } => absent_file_limitations.as_deref(),
            Self::NoChange { .. } | Self::Unavailable { .. } => None,
        }
    }

    /// The changed files only diff analysis covers; empty without a change.
    pub(crate) fn diff_only_files(&self) -> &[(String, DiffOnlySource)] {
        match self {
            Self::Changed { diff_only, .. } => diff_only,
            Self::NoChange { .. } | Self::Unavailable { .. } => &[],
        }
    }

    /// Whether the diff was read from the live working tree rather than
    /// committed history, including when that diff is empty.
    pub(crate) fn is_working_tree(&self) -> bool {
        matches!(
            self,
            Self::Changed {
                working_tree: true,
                ..
            } | Self::NoChange {
                working_tree: true,
                ..
            }
        )
    }

    /// The `ripr check` flags that select this same diff.
    pub(crate) fn check_selector(&self) -> &'static str {
        if self.is_working_tree() || !self.untracked_diff_only_files().is_empty() {
            " --worktree"
        } else {
            ""
        }
    }

    /// Stable JSON state value.
    pub(crate) fn state(&self) -> &'static str {
        match self {
            Self::Changed { .. } => "changed",
            Self::NoChange { .. } => "no_change",
            Self::Unavailable { .. } => "unavailable",
        }
    }

    pub(crate) fn base(&self) -> Option<&str> {
        match self {
            Self::Changed { base, .. } | Self::NoChange { base, .. } => base.as_deref(),
            Self::Unavailable { .. } => None,
        }
    }

    pub(crate) fn is_changed(&self) -> bool {
        matches!(self, Self::Changed { .. })
    }

    /// Whether the seam budget keeps this seam past its cut: pilot can
    /// recommend it and it is on a changed line. A changed seam pilot cannot
    /// recommend would only displace an actionable one.
    pub(crate) fn keeps_past_budget(&self, entry: &ClassifiedSeam) -> bool {
        super::ranking::is_actionable(entry) && self.touches(entry)
    }

    /// Whether a changed new-side line falls inside the seam's source span
    /// (parser-owned match-head lines, otherwise the expression-text span).
    pub(crate) fn touches(&self, entry: &ClassifiedSeam) -> bool {
        self.touches_seam(&entry.seam)
    }

    /// [`Self::touches`] for a seam not yet classified, so the change's own
    /// classification can skip evidence for seams off the changed lines.
    pub(crate) fn touches_seam(&self, seam: &RepoSeam) -> bool {
        let Self::Changed { root, lines, .. } = self else {
            return false;
        };
        let file = seam.file();
        let relative = file.strip_prefix(root).unwrap_or(file);
        let Some(changed) = lines.get(&normalized(relative)) else {
            return false;
        };
        let (start, end) = seam.source_lines().unwrap_or_else(|| {
            let start = seam.display_line();
            (
                start,
                start + seam.expression().lines().count().saturating_sub(1),
            )
        });
        changed.range(start..=end).next().is_some()
    }
}

/// What folding the change's own classification into the inventory did.
#[derive(Debug)]
pub(crate) struct ChangeClassification<'a> {
    /// Cut seams on changed lines added to the ranked population.
    pub(crate) added: usize,
    /// The seam limit the change's caveat cites, if it still applies.
    pub(crate) caveat_limit: Option<&'a SeamLimitInfo>,
    /// Recorded coverage only after a successful supplement, empty on recovery.
    pub(crate) absent_file_limitations: Option<Vec<AnalysisLimitation>>,
    /// The classification's pass-wide limitations (#13340); empty unless its
    /// evidence warm failed.
    pub(crate) evidence_limitations: Vec<AnalysisLimitation>,
    /// Why the change could not be classified, when it could not.
    pub(crate) error: Option<String>,
}

/// The analyzed seams on a change's lines.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ChangeSeams {
    /// Seams whose span overlaps a changed new-side line.
    pub(crate) touched: usize,
    /// Of those, the ones pilot withholds as static limitations
    /// (`opaque` or an `*_unknown` class).
    pub(crate) withheld: usize,
    /// `(analyzed, total)` when the inventory seam limit left seams
    /// unclassified: the change may have seams among them.
    pub(crate) unanalyzed: Option<(usize, usize)>,
    /// Of the touched seams the inventory reads as strongly gripped, the
    /// ones whose changed code `ripr check` reads as a gap or a limit
    /// (#15278). Pilot judges the whole spot and check the changed lines, so
    /// "already gripped" alone would contradict check for these.
    pub(crate) check_reads_open: usize,
    /// Whether a gripped seam was on the change but `ripr check` could not
    /// confirm its reading of the changed code (it failed or ran out of
    /// pilot's deadline), so "already gripped" must not stand alone.
    pub(crate) check_unconfirmed: bool,
    /// Of the touched seams pilot withholds, the ones whose changed code
    /// `ripr check` reads as a gap (#16230). Pilot never ranks them, so
    /// check's Start here can name one while pilot leads elsewhere.
    pub(crate) check_reads_withheld_gap: usize,
}

/// Slash-separated path without leading `./`, so the seam inventory's paths
/// and the diff's root-relative paths compare equal.
fn normalized(path: &Path) -> String {
    let mut text = display_path(path);
    while let Some(stripped) = text.strip_prefix("./") {
        text = stripped.to_string();
    }
    text
}
