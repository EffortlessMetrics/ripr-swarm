use super::test_stub::{StubRoute, StubRouteDecision};
use super::{CheckInput, Mode};
use crate::agent::loop_commands::{bound_root, bound_root_path, root_path_display, shell_arg};
use std::path::Path;

/// What tree content a check run analyzed (#6304, #7257): the live working
/// tree (explicit `--worktree` or the dirty-workspace default), a fixed
/// supplied scope (`--diff`, `--candidate-tree`), or committed history (an
/// explicit or resolved base, including `--committed`). The canonical triage
/// adapter binds the DTO diff-source from this, never by deriving it from
/// `output.base`: both committed and worktree runs resolve a base, while a
/// supplied scope has none — base presence identifies neither mode. Bind it
/// from the effective analysis source, not from the `--worktree` flag alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CheckDiffProvenance {
    Worktree,
    SuppliedScope,
    CommittedHistory,
}

impl CheckDiffProvenance {
    /// Provenance of the tree this check actually analyzed (#7257).
    ///
    /// `worktree_run` is the effective live source already used for analysis
    /// (explicit `--worktree` **or** the dirty-workspace default). Selecting
    /// from the `--worktree` flag alone misattributes that dirty default as
    /// committed history. `--diff` / `--candidate-tree` stay a supplied
    /// scope even when the checkout is dirty. Explicit `--committed` keeps
    /// `worktree_run` false.
    pub(crate) fn from_effective_source(worktree_run: bool, supplied_scope: bool) -> Self {
        if worktree_run {
            Self::Worktree
        } else if supplied_scope {
            Self::SuppliedScope
        } else {
            Self::CommittedHistory
        }
    }
}

/// The repair route the check pipeline computed for its selected finding
/// (#8166 Slice C): the seam identity `ripr repair` accepts for that
/// finding, established by the producer-owned repair-admission gate in
/// `app::task_first`. Absent means no repair line is printed: ineligible,
/// ambiguous, truncated, and unbound findings get no route.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RepairRoute {
    pub(crate) finding_id: String,
    /// The exact seam ID the repair resolver accepts for this finding.
    pub(crate) seam_id: String,
    /// The production file whose uncommitted changes make `ripr repair`
    /// refuse this seam today (its inline `#[cfg(test)]` module is the edit
    /// target and starts only from the committed file). When set, the check
    /// screen states the commit-or-stash requirement instead of offering the
    /// repair start as a runnable next action.
    pub(crate) uncommitted_target: Option<String>,
    /// Tracked files that differ from HEAD and make the start refuse until
    /// they are committed (#13636): the before phase's own dirty-premise
    /// preflight, then its exact surface check's test files
    /// (`app::repair_attempt::seam_start_refused_files`, #16519).
    /// Every reported path is kept and spelled relative to the analyzed root,
    /// paths outside it as `../...`, as the gap-bound route spells them. A
    /// non-empty list means the start refuses; when set, the check screen
    /// prints their commit before the repair start.
    pub(crate) uncommitted_files: Vec<String>,
}

impl RepairRoute {
    /// The subject of this route's commit step ([`commit_step_subject`]),
    /// over the same files [`Self::commit_prerequisite`] commits.
    pub(crate) fn commit_subject(&self) -> &'static str {
        let mut files = self.uncommitted_files.clone();
        files.extend(self.uncommitted_target.iter().cloned());
        commit_step_subject(&files)
    }

    /// The commit step that must precede `ripr repair` (#13636): every dirty
    /// file the start refuses over (`uncommitted_files`) plus a held inline
    /// target, so committing the named files clears the dirty-premise refusal
    /// this run observed. `None` when no dirty premise holds.
    pub(crate) fn commit_prerequisite(&self, root_display: &str) -> Option<String> {
        if self.uncommitted_files.is_empty() {
            return None;
        }
        let mut files = self.uncommitted_files.clone();
        if let Some(target) = &self.uncommitted_target
            && !files.contains(target)
        {
            files.push(target.clone());
        }
        commit_prerequisite_command(root_display, &files)
    }
}

/// What a printed commit step before a repair start records, in the words
/// "Commit your {subject} first" (#16519): `production change` while every
/// file is outside the test surface (the dirty-premise case, #13636), else
/// `change`, because the start also refuses an uncommitted test file (the
/// selected test file or one outside the packet's surface) and calling that a
/// production change would misname it.
pub(crate) fn commit_step_subject(files: &[String]) -> &'static str {
    if files
        .iter()
        .any(|file| crate::analysis::is_test_surface_path(file))
    {
        "change"
    } else {
        "production change"
    }
}

/// `git -C <root> --literal-pathspecs commit -m "<message>" -- <files>`: the
/// one commit spelling every repair route prints before its start (#10698,
/// #13636), and the editor's blocked repair start (#13636). `None` for an
/// empty file list.
///
/// The command runs from any directory: `git -C <root>` anchors it at the
/// analyzed root, `--literal-pathspecs` keeps names like `src/[ab].py`
/// literal, and the files are shell-quoted and spelled relative to that root.
/// A file name holding a line break never reaches it: the dirty-premise
/// sources refuse such a name
/// ([`super::repair_attempt::refuse_line_break_paths`]), so the route is
/// withheld rather than offered without its commit (#16381).
pub(crate) fn commit_prerequisite_command(root_display: &str, files: &[String]) -> Option<String> {
    if files.is_empty() {
        return None;
    }
    let files = files
        .iter()
        .map(|file| shell_arg(file))
        .collect::<Vec<_>>()
        .join(" ");
    Some(format!(
        "git -C {} --literal-pathspecs commit -m \"<message>\" -- {files}",
        shell_arg(root_display)
    ))
}

/// Why no path commit can be printed over a set of files (#16409, #16518):
/// `git commit -- <files>` would not record each `files` entry as the user
/// has it. Staged work the worktree copy lacks would be replaced, an
/// untracked file would fail the commit, and a skip-worktree or unreadable
/// entry is not known to commit. Built once by [`path_commit_unsafe`] and
/// shared by `ripr check`, `ripr pilot` and the editor, so every surface
/// names the same files, reasons and read-only inspect command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PathCommitUnsafe {
    /// Every hazardous file, in the order the hazards were reported.
    pub(crate) files: Vec<String>,
    /// One reason per file, joined for one advisory line.
    pub(crate) reasons: String,
    /// The read-only command that shows the user what a commit would lose.
    pub(crate) inspect: String,
    /// What the user does before rerunning: commit, add or unstage the files,
    /// or finish or abort the Git operation a path commit cannot run under.
    pub(crate) remedy: String,
}

impl PathCommitUnsafe {
    /// The one-line advisory: no start, the reasons, the inspect command,
    /// and `rerun` (the command that prints the start again once the files
    /// are committed, added or unstaged).
    pub(crate) fn advisory(&self, rerun: &str) -> String {
        format!(
            "no repair start offered: no commit ripr can print records your files as they are: {}; inspect them with `{}`, then {} and rerun `{rerun}`",
            self.reasons, self.inspect, self.remedy
        )
    }
}

/// [`PathCommitUnsafe`] for `hazards`, with the inspect command bound to
/// `root_display`. The inspect command is read-only: `git -C <root>
/// --literal-pathspecs diff --cached -- <files>` over files with staged
/// work, `git -C <root> --literal-pathspecs status --short
/// --untracked-files=all -- <files>` when every file is untracked, and
/// `status -v --untracked-files=all` for a mix, which prints the staged diff
/// and names the untracked files in one command. `--untracked-files=all`
/// keeps an untracked file named even under `status.showUntrackedFiles=no`.
pub(crate) fn path_commit_unsafe(
    root_display: &str,
    hazards: &[(String, crate::edit_cage::PathCommitHazard)],
) -> PathCommitUnsafe {
    use crate::edit_cage::PathCommitHazard;
    let quoted = |files: &[&str]| {
        files
            .iter()
            .map(|file| shell_arg(file))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let staged: Vec<&str> = hazards
        .iter()
        .filter(|(_, hazard)| *hazard != PathCommitHazard::Untracked)
        .map(|(file, _)| file.as_str())
        .collect();
    let all: Vec<&str> = hazards.iter().map(|(file, _)| file.as_str()).collect();
    // #16440: an in-progress merge, cherry-pick, revert or rebase pick blocks every path
    // commit at once, so it is named once, with Git's own next steps, and the
    // inspect command is `git status`, which names the operation.
    if let Some(operation) = hazards.iter().find_map(|(_, hazard)| match hazard {
        PathCommitHazard::OperationInProgress(operation) => Some(*operation),
        _ => None,
    }) {
        let (name, finish, abort) = operation.name_and_steps();
        let effect = match operation {
            crate::edit_cage::PathCommitOperation::Revert => {
                "a commit naming files would end the revert and drop its state"
            }
            _ => "Git refuses a commit naming files until it is finished",
        };
        return PathCommitUnsafe {
            files: all.into_iter().map(str::to_string).collect(),
            reasons: format!(
                "a {name} is in progress ({effect}); finish it with `{finish}` or abort it with `{abort}`"
            ),
            inspect: format!("git -C {} status", shell_arg(root_display)),
            remedy: format!("finish or abort the {name}"),
        };
    }
    let inspect = if staged.is_empty() {
        format!(
            "git -C {} --literal-pathspecs status --short --untracked-files=all -- {}",
            shell_arg(root_display),
            quoted(&all)
        )
    } else if staged.len() != all.len() {
        format!(
            "git -C {} --literal-pathspecs status -v --untracked-files=all -- {}",
            shell_arg(root_display),
            quoted(&all)
        )
    } else {
        format!(
            "git -C {} --literal-pathspecs diff --cached -- {}",
            shell_arg(root_display),
            quoted(&staged)
        )
    };
    let reasons = hazards
        .iter()
        .map(|(file, hazard)| (crate::output::path::prose_path_text(file), hazard))
        .map(|(file, hazard)| match hazard {
            PathCommitHazard::StagedDiffers => format!(
                "`{file}` has staged changes that differ from its working copy (a commit naming it would replace them with the working copy)"
            ),
            PathCommitHazard::Untracked => {
                format!("`{file}` is untracked (a commit naming it would fail)")
            }
            PathCommitHazard::Unverified => format!(
                "`{file}`'s staged and working copies could not be read (a commit naming it is not known to be safe)"
            ),
            // Handled above: an operation is named once for every file.
            PathCommitHazard::OperationInProgress(_) => String::new(),
        })
        .collect::<Vec<_>>()
        .join("; ");
    PathCommitUnsafe {
        files: all.into_iter().map(str::to_string).collect(),
        reasons,
        inspect,
        remedy: "commit, add or unstage them yourself".to_string(),
    }
}

/// What a surface that prints a seam repair start may print before it, from
/// the before phase's own dirty-premise preflight (#16381). `ripr pilot`
/// observes it once per run through [`seam_start_premise`], in `ripr check`'s
/// order (`seam_route` in `task_first`), so the two screens cannot disagree
/// about whether the printed start can begin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SeamStartPremise {
    /// The tracked files the start refuses over until they are committed
    /// (`seam_start_refused_files`): the production files the preflight
    /// names, including deleted files and dirty files carrying an inline
    /// `#[cfg(test)]` module other than the held target (#16408), then the
    /// test-surface, symlinked, oversized or unreadable files the exact
    /// surface check names (#16519). Empty when neither names a file.
    /// `commit_hazards` names each of those files that `git commit --
    /// <files>` would not record as the user has it (#16409), from the edit
    /// cage's own path probe; a surface prints no path commit over them.
    Dirty {
        files: Vec<String>,
        commit_hazards: Vec<(String, crate::edit_cage::PathCommitHazard)>,
    },
    /// No start may be printed: `ripr check`'s one-line advisory for a root
    /// whose start refuses whatever is committed (#15488).
    Withheld(String),
    /// The preflight could not be read, so whether the start begins is not
    /// established; no start may be printed, and `ripr check`'s one-line
    /// advisory for the same state is shown. Never read as clean (#16409).
    Unreadable(String),
}

/// The [`SeamStartPremise`] at `root` for the seam `entry`, whose dirty held
/// inline target is `held_target` (reported separately by the caller): an
/// unreadable premise, or an exact surface check that could not run, offers no start
/// ("could not validate the prerequisites"), as `ripr check` does. A clean
/// premise below a subdirectory root that check's gate withholds, or a dirty
/// premise at any root that is not the exact Git top-level (where the
/// attempt refuses whatever is committed), names that top-level with check's
/// subdirectory advisory instead of a commit step and start. Otherwise the
/// premise is returned as is.
pub(crate) fn seam_start_premise(
    root: &Path,
    held_target: Option<&str>,
    entry: &crate::analysis::ClassifiedSeam,
) -> SeamStartPremise {
    let Ok(files) = super::repair_attempt::seam_start_refused_files(root, held_target, entry)
    else {
        return SeamStartPremise::Unreadable(
            RepairRouteRefusal::unreadable_premise(
                root,
                RepairRouteRefusal::SeamRouteUnavailable {
                    reason: "could not validate the prerequisites for the repair start",
                },
            )
            .advisory(""),
        );
    };
    // The attempt refuses every root that is not the exact Git top-level,
    // a standalone nested Cargo project included, so no start or commit
    // step spelled from such a root can run: name the top-level instead,
    // clean premise or dirty, as `ripr check` does (#15488, #16428).
    let top = crate::edit_cage::exact_git_top_level_above(root);
    if let Some(top) = top {
        return SeamStartPremise::Withheld(
            RepairRouteRefusal::SubdirectoryRoot {
                top_level: root_path_display(&top),
            }
            .advisory(""),
        );
    }
    let commit_hazards = if files.is_empty() {
        Vec::new()
    } else {
        crate::edit_cage::path_commit_hazards(root, &files)
    };
    SeamStartPremise::Dirty {
        files,
        commit_hazards,
    }
}

/// The gap-bound repair start the check pipeline computed for a TypeScript
/// finding whose repair packet validates (#9103, RIPR-SPEC-0311): the
/// canonical gap id and the diff base this run analyzed, which the printed
/// `ripr agent repair --gap-id ... --base ... --phase before` start replays.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GapRepairRoute {
    pub(crate) finding_id: String,
    pub(crate) gap_id: String,
    pub(crate) base: String,
    /// Tracked production files that differ from HEAD in the analyzed tree
    /// (#10698). The start refuses to begin while any exist, so the check
    /// screen prints their commit before the start. Empty on a clean tree.
    pub(crate) uncommitted_files: Vec<String>,
}

impl GapRepairRoute {
    /// The commit step that must precede the gap-bound start when the analyzed
    /// tree has uncommitted production edits (#10698). `None` on a clean tree.
    pub(crate) fn commit_prerequisite(&self, root_display: &str) -> Option<String> {
        commit_prerequisite_command(root_display, &self.uncommitted_files)
    }
}

/// Why the check pipeline offered no repair start for its selected finding
/// (#8729). Producer-owned at the decision site in
/// `app::task_first::check_repair_route`, so the rendered advisory names
/// the state instead of leaving the repair line's absence silent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RepairRouteRefusal {
    GapRouteUnavailable {
        reason: &'static str,
    },
    /// The seam start's prerequisites could not be established (#13636): its
    /// dirty-premise preflight was unreadable, or a committed-only run left
    /// dirty tracked files under the root unanalyzed.
    SeamRouteUnavailable {
        reason: &'static str,
    },
    /// The run's analysis is incomplete (#11136): the after phase refuses a
    /// before artifact like that, so no gap-bound start is printed.
    /// `limitation` names the cause and the recovery.
    AnalysisIncomplete {
        limitation: String,
    },
    /// The repository has no commits yet (#16959): a start needs a committed
    /// base, so rerunning `ripr check` as-is refuses too. `check` is the shared
    /// first-commit command doctor and check print; it reports findings
    /// but cannot start a repair, so the refusal leads with the commit.
    UnbornHead {
        check: String,
    },
    /// The root is not inside any Git repository (#17728): a copied example
    /// or an extracted archive. A start needs a committed base, so rerunning
    /// `ripr check` there refuses the same way; the recovery is a repository.
    NoGitRepository,
    /// The check read a patch (`--diff`) rather than Git revisions, and the
    /// seam start needs uncommitted files committed first. Rerunning the same
    /// `ripr check --diff` refuses the same way, so the recovery names the
    /// Git-selected check that can print the start.
    PatchHasNoRevisions,
    /// A TypeScript or Python finding whose gap-bound start is otherwise
    /// ready, read from a patch (`--diff`) with no `--base` (#17363). The
    /// start binds to the analyzed base, so the recovery is the Git-selected
    /// check that prints it; the language is not the reason.
    PatchNeedsBase {
        language: String,
    },
    /// The finding has no canonical gap to bind a seam from.
    NoCanonicalGap,
    /// A TypeScript/JavaScript preview finding whose repair packet is not
    /// complete: the delegated loop starts from a complete packet's gap id,
    /// not from a Rust seam, so the absent seam is not the reason.
    PreviewPacketNotComplete {
        language: String,
        reason: String,
        /// The observed TypeScript calls skip the changed input.
        missed_input: bool,
        /// The blocker is a static limit raised from the changed production
        /// code, which no test change clears (#17693).
        production_side_limit: bool,
        /// The finding reads `static_unknown` with no structured static limit:
        /// its Next step says whether a test notices the change is not
        /// established and asks for a hand check, so the line must not ask for
        /// a new or stronger assertion (#19440).
        exposure_not_established: bool,
        /// The finding is `no_static_path` and its own Next step asks for
        /// inspection of existing test calls first and a new test only when
        /// none observes the change (#18347).
        inspect_first: bool,
    },
    /// The finding's file belongs to a language adapter whose findings the
    /// seam inventory behind `ripr repair` cannot bind (#9102). The
    /// inventory is built from the Rust index only, so no seam exists for
    /// this file; a terminal state, not a stale id.
    NoSeamInventory {
        language: String,
        file: String,
    },
    /// The root is below the Git top-level, where a repair attempt cannot
    /// start (#15488): a start printed here would refuse at the before
    /// phase, so the check screen names the top-level instead.
    SubdirectoryRoot {
        top_level: String,
    },
    /// The start's dirty premise needs a commit first, but no path commit
    /// ripr can print records those files as the user has them (#16518), so
    /// neither the commit nor the start is printed.
    PathCommitUnsafe(PathCommitUnsafe),
    /// The root's typed config could not be loaded.
    ConfigUnreadable,
    /// Classifying seams in the finding's file failed.
    ClassificationFailed,
    /// Classifying seams in the finding's file was stopped because the check
    /// time budget ran out. The lookup runs after the analysis and spends
    /// only what the analysis left of `--timeout`, so a file with thousands
    /// of spots cannot keep `ripr check` running past its budget.
    LookupBudgetSpent,
    /// The repo seam-limit authority was unreadable, or the classified
    /// candidate set exceeded the configured limit.
    SeamLimit,
    /// No classified seam in the finding's file binds this finding.
    /// `seams_in_file` is how many classified seams the file holds, so the
    /// advisory never says "no seam" where `ripr repair` lists seams (#10702).
    NoBindingSeam {
        seams_in_file: usize,
    },
    /// Several same-kind spots sit on this finding's changed line (one per
    /// comparison in `a < b && c == d`) and none is more specific than the
    /// others, so no single spot binds the finding (#15157). `spots` holds
    /// each tied spot's code, in file order.
    SeveralSpotsOnChangedLine {
        spots: Vec<String>,
    },
    /// The changed line moved a limit (`total >= 100` to `total >= 200`), and
    /// `ripr repair` reads only the new line (#22981). It would ask for a test
    /// at the new limit, which does not tell the two versions apart.
    MovedLimit(crate::analysis::MovedLimitValues),
    /// The finding itself is `exposed`: the related tests already notice the
    /// change, so there is nothing to repair whatever the seam view says
    /// (#10702).
    FindingAlreadyExposed,
    /// `check` reads a gap or limitation for this change, while the
    /// repository-wide seam view `ripr repair` reads already counts the bound
    /// seam as gripped. The advisory names that one difference instead of
    /// quoting repair's "no gap remains" beside check's gap (#10702).
    SeamGrippedFindingNot,
    /// Several classified seams bind this finding; the check screen never
    /// picks one silently.
    SeveralBindingSeams,
    /// The one binding seam failed the shared repair-admission gate.
    Ineligible {
        reason: String,
        /// The gate's refusal kind, so the check screen words a not-ready
        /// route without parsing `reason` (#9244).
        kind: super::task_first::RefusalKind,
        /// The producer-owned missing-evidence list behind a not-ready route.
        missing: Vec<String>,
        /// A related test already supplies the changed boundary input and
        /// only its oracle is weak (#10622).
        boundary_input_observed: bool,
    },
}

/// Longest tied-spot snippet the repair-start note quotes (#15157).
const TIED_SPOT_CHARS: usize = 80;

/// One tied spot's code on one bounded line: a seam's expression keeps its
/// source line breaks (a multi-line string or call), and the refusal is one
/// advisory line, so collapse whitespace and cut a long snippet with `…`.
fn one_line_spot(spot: &str) -> String {
    let collapsed = spot.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= TIED_SPOT_CHARS {
        return collapsed;
    }
    let mut bounded: String = collapsed.chars().take(TIED_SPOT_CHARS).collect();
    bounded.push('…');
    bounded
}

impl RepairRouteRefusal {
    /// The refusal for a premise that could not be read: commit once first
    /// when `HEAD` is unborn (#16959; rerunning `ripr check` would refuse the
    /// same way, and the first-commit check cannot start a repair),
    /// name the missing repository when the root is outside any Git
    /// repository (#17728; a rerun there refuses the same way too), else
    /// `fallback`.
    pub(crate) fn unreadable_premise(root: &Path, fallback: Self) -> Self {
        if !matches!(
            crate::analysis::probe_head_ref_state(root, None),
            crate::analysis::HeadRefState::Unborn
        ) {
            if crate::analysis::root_is_outside_git(root, None) {
                return Self::NoGitRepository;
            }
            return fallback;
        }
        let root_arg = shell_arg(&bound_root(&root.to_string_lossy()));
        Self::UnbornHead {
            check: crate::domain::unborn_first_commit_check_command(&root_arg),
        }
    }

    /// The one-line advisory for the check triage screen (#8729).
    /// `full_gate_command` is the bound `ripr repair <finding-id>` command
    /// for this navigation. The seam-budget arm names its own recovery instead: the full
    /// gate re-checks the same truncated authority, so pointing there would
    /// repeat the refusal. A finding with no canonical gap (#9244) never
    /// reaches a seam, so the gate would answer with the same refusal; it
    /// names the Next step already on the screen instead. A finding no seam
    /// binds to (#9244) gets the same recovery: with no binding seam the check
    /// screen has nothing for the gate to start from, so it names the Next step.
    pub(crate) fn advisory(&self, full_gate_command: &str) -> String {
        let gate = || format!("run `{full_gate_command}` for the full gate's answer");
        match self {
            Self::GapRouteUnavailable { reason } | Self::SeamRouteUnavailable { reason } => format!(
                "no repair start offered: {reason}; inspect the current workspace and rerun `ripr check`"
            ),
            Self::UnbornHead { check } => format!(
                "no repair start offered: this repository has no commits yet, and a repair start needs a committed base; commit once first (`{check}` analyzes your `git add`-ed files but cannot start a repair)"
            ),
            Self::NoGitRepository => "no repair start offered: this root is not inside a Git \
                 repository, and a repair start needs a committed base; commit the project \
                 without the change first (`git init`, then commit), make the change, then run \
                 `ripr check` there without `--diff` and use the start it prints"
                .to_string(),
            Self::AnalysisIncomplete { limitation } => format!(
                "no repair start offered: the analysis is incomplete ({limitation}), so a repair started now could not be verified afterward; resolve that, rerun `ripr check`, or add the missing test by hand from the packet above"
            ),
            Self::PatchHasNoRevisions => "no repair start offered: this check read a patch, \
                 not Git revisions, so it cannot vouch for the uncommitted files a repair start \
                 needs committed; commit them, then run `ripr check` without `--diff` and use \
                 the start it prints"
                .to_string(),
            Self::PatchNeedsBase { language } => format!(
                "no repair start offered: this check read a patch (`--diff`) without a base, \
                 and the `ripr agent repair --gap-id` start for this {language} finding binds \
                 to the Git base the change was analyzed against; rerun `ripr check --base <base>` \
                 without `--diff` and use the start it prints"
            ),
            Self::NoCanonicalGap => {
                "no repair start offered: this finding has no gap ID, so there is \
                 no gap to start a repair from; follow the Next step above"
                    .to_string()
            }
            Self::PreviewPacketNotComplete {
                language,
                reason,
                production_side_limit: true,
                ..
            } => format!(
                "no repair start offered: ripr has no complete repair packet for this {language} \
                 finding ({reason}); a test change cannot clear that limit, so check the changed \
                 code by hand instead of adding a test (`ripr check --format human-full` prints \
                 the Static limitation guidance)"
            ),
            Self::PreviewPacketNotComplete {
                language,
                reason,
                inspect_first: true,
                ..
            } => format!(
                "no repair start offered: ripr has no complete repair packet for this \
                 {language} finding ({reason}); inspect existing test calls as the Next step \
                 above says; add a test only if none observes this change, then rerun `ripr check`"
            ),
            Self::PreviewPacketNotComplete {
                language,
                reason,
                missed_input,
                exposure_not_established,
                ..
            } => {
                let action = if language == "Python" {
                    "follow the Safe next action above"
                } else if *missed_input {
                    "add the missing input described in the Next step above"
                } else if *exposure_not_established {
                    "whether a test notices this change is not established, so check it by hand \
                     as the Next step above says before adding or strengthening a test"
                } else {
                    "add or strengthen the test by hand as the Next step above says"
                };
                format!(
                    "no repair start offered: ripr has no complete repair packet for this \
                     {language} finding ({reason}); {action}, then rerun `ripr check`"
                )
            }
            // #17401: TypeScript, JavaScript and Python can start from a gap
            // (`ripr agent repair --gap-id`), so the Rust-only spot list is
            // not why this finding has no start; say what is missing.
            Self::NoSeamInventory { language, .. }
                if matches!(language.as_str(), "TypeScript" | "JavaScript" | "Python") =>
            {
                format!(
                    "no repair start offered: ripr has no startable repair packet for this \
                     {language} finding yet; add the missing check by hand as the steps above \
                     say, then rerun `ripr check`"
                )
            }
            Self::NoSeamInventory { language, file } => format!(
                "no repair start offered: {}",
                super::task_first::no_seam_inventory_reason_plain(language, file)
            ),
            Self::SubdirectoryRoot { top_level } => format!(
                "no repair start offered: this root is not the exact Git top-level \
                 ({top_level}), and a repair attempt starts only there; rerun \
                 `ripr check` from {top_level}, then use the start it prints there"
            ),
            Self::PathCommitUnsafe(unsafe_commit) => unsafe_commit.advisory("ripr check"),
            Self::ConfigUnreadable => "no repair start offered: the root's config could not be \
                 read; fix the ripr.toml error at the root, then rerun `ripr check`"
                .to_string(),
            Self::ClassificationFailed => format!(
                "no repair start offered: classifying the finding's spots failed; \
                 `{full_gate_command}` may print the underlying error"
            ),
            Self::LookupBudgetSpent => format!(
                "no repair start offered: looking it up ran out of the \
                 check time budget (`--timeout`), so it was stopped; the finding above is \
                 complete, and `{full_gate_command}` looks the start up without that budget"
            ),
            Self::SeamLimit => {
                format!(
                    "no repair start offered: the limit on how many gaps ripr analyzes left the repair candidates unreadable or truncated; {}",
                    super::task_first::WIDEN_SEAM_BUDGET
                )
            }
            Self::NoBindingSeam { seams_in_file: 0 } => {
                "no repair start offered: ripr found no spot in this \
                 finding's file to bind it to, so there is no spot to start a repair from; \
                 follow the Next step above"
                    .to_string()
            }
            Self::NoBindingSeam { seams_in_file } => format!(
                "no repair start offered: ripr found {seams_in_file} {} in this finding's \
                 file, but could not tie one to this finding's changed line, so it cannot pick one \
                 for you; `ripr pilot` lists them, or follow the Next step above",
                if *seams_in_file == 1 { "spot" } else { "spots" }
            ),
            Self::SeveralSpotsOnChangedLine { spots } => {
                const NAMED: usize = 3;
                let mut named = spots
                    .iter()
                    .take(NAMED)
                    .map(|spot| format!("`{}`", one_line_spot(spot)))
                    .collect::<Vec<_>>()
                    .join(", ");
                if spots.len() > NAMED {
                    named.push_str(&format!(" and {} more", spots.len() - NAMED));
                }
                format!(
                    "no repair start offered: this finding's changed line holds {} spots \
                     ({named}) and ripr will not pick one for you; follow the Next step above",
                    spots.len()
                )
            }
            Self::MovedLimit(values) => format!(
                "no repair start offered: this change moved a limit, and `ripr repair` reads only \
                 the new line, so it would ask for a test at {new}, which does not tell the old \
                 line from the new one; {next}",
                new = values.new_limit,
                next = match values.asked {
                    Some(asked) => format!(
                        "write the test with {asked} instead, then rerun `ripr check`"
                    ),
                    None => "the function returns the same result with the old and the new \
                             limit for every input, so no test can"
                        .to_string(),
                },
            ),
            Self::FindingAlreadyExposed => "no repair start offered: nothing to repair here; \
                 the related tests already notice this change (exposed)"
                .to_string(),
            Self::SeamGrippedFindingNot => "no repair start offered: `ripr check` reads a gap \
                 or limit for this change, but `ripr repair` judges the surrounding code as a whole and finds \
                 its tests already notice changes there (exposed), so it has no gap to start \
                 from; follow the Next step above"
                .to_string(),
            Self::SeveralBindingSeams => "no repair start offered: several gaps bind this finding \
                 and the check screen never picks one; `ripr repair` needs the ID of the gap \
                 you choose"
                .to_string(),
            Self::Ineligible {
                kind: super::task_first::RefusalKind::RouteNotReady,
                missing,
                boundary_input_observed,
                ..
            } => {
                let observed_boundary = *boundary_input_observed
                    && missing
                        .iter()
                        .any(|item| super::task_first::is_boundary_value_discriminator(item));
                if observed_boundary {
                    // #10622: the input is already there; only the assertion
                    // is weak, so do not say the boundary evidence is missing.
                    // #10644: plain phrases for the human reader; the machine
                    // `missing` list stays internal.
                    let others: Vec<String> = missing
                        .iter()
                        .filter(|item| !super::task_first::is_boundary_value_discriminator(item))
                        .map(|item| super::task_first::humanize_route_evidence(item))
                        .collect();
                    let also = if others.is_empty() {
                        String::new()
                    } else {
                        format!(" It is also still missing: {}.", others.join("; "))
                    };
                    format!(
                        "no repair start offered: a related test already reaches the changed \
                         boundary input, but ripr grades its assertion as a weak check, so ripr \
                         cannot build a repair packet for this finding yet.{also} \
                         Follow the Next step above, then rerun `ripr check`"
                    )
                } else if missing.is_empty() {
                    "no repair start offered: ripr cannot build a repair packet for this \
                     finding yet because the static evidence is not complete enough to name a \
                     safe test target; follow the Next step above, then rerun `ripr check`"
                        .to_string()
                } else {
                    // #10644: name each missing fact in plain words on this
                    // human screen; the underlying list keeps internal codes.
                    let plain: Vec<String> = missing
                        .iter()
                        .map(|item| super::task_first::humanize_route_evidence(item))
                        .collect();
                    format!(
                        "no repair start offered: ripr cannot build a repair packet for this \
                         finding yet because it is still missing: {}; follow the Next step \
                         above, then rerun `ripr check`",
                        plain.join("; ")
                    )
                }
            }
            Self::Ineligible { reason, .. } => {
                format!("no repair start offered: {reason}; {}", gate())
            }
        }
    }
}

/// What the check pipeline decided about the repair route for its selected
/// finding (#8729): the route to print, a named refusal to disclose, or a
/// deliberate silence. Silence covers a static-limited finding — its
/// limitation guidance already renders on the same screen — and runs with
/// no selected finding at all.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CheckRepairRoute {
    Route(RepairRoute),
    /// A TypeScript finding with a validated repair packet: a gap-bound
    /// start instead of a seam-bound one (#9103).
    GapRoute(GapRepairRoute),
    Refused(RepairRouteRefusal),
    Silent,
}

/// Copy-pasteable sibling commands for a selected finding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FindingNavigation {
    explain_prefix: String,
    context_prefix: String,
    list_prefix: String,
    /// [`Self::worktree_list_command`]; `None` for legacy navigation.
    worktree_list_command: Option<String>,
    stub_prefix: String,
    repair_suffix: String,
    /// The analyzed root as the printed commands spell it (`.` for legacy).
    root_display: String,
    /// Resolver decisions for the selected finding and typed ambiguities
    /// within the displayed hidden window, each keyed by finding identity.
    stub_routes: Vec<StubRoute>,
    /// The repair route the check pipeline computed for its selected
    /// finding (#8166 Slice C). Absent means no route is printed.
    repair_route: Option<RepairRoute>,
    /// The start of the gap the selected finding leads ahead of, when the
    /// selected finding has none (#21212). Its own field, so the selected
    /// finding keeps its refusal.
    displaced_repair_route: Option<RepairRoute>,
    /// The gap-bound repair start for a TypeScript finding (#9103). Absent
    /// unless the check pipeline validated the finding's repair packet.
    gap_repair_route: Option<GapRepairRoute>,
    /// The named refusal when the check pipeline selected a finding but
    /// offered it no repair start (#8729). Absent on a computed route and
    /// on deliberate silence (static-limited findings, no selected
    /// finding).
    repair_route_refusal: Option<RepairRouteRefusal>,
    /// The check subject is an immutable candidate tree that `explain` cannot
    /// replay, so the JSON `finding_routes` projection must not name commands
    /// that would analyze the live checkout instead (#11976).
    finding_routes_withheld: bool,
}

/// The ` --was CONDITION` a stub command ends with, or nothing.
pub(crate) fn stub_was_args(was: Option<&str>) -> String {
    was.map_or_else(String::new, |was| format!(" --was {}", shell_arg(was)))
}

/// True when `token` can be pasted into a shell command unquoted.
fn shell_safe_token(token: &str) -> bool {
    !token
        .chars()
        .any(|c| c.is_whitespace() || "'\"`$\\;&|<>()*?[]{}!#~".contains(c))
}

impl FindingNavigation {
    pub(crate) fn legacy() -> Self {
        Self {
            explain_prefix: "ripr explain".to_string(),
            context_prefix: "ripr context".to_string(),
            list_prefix: "ripr check".to_string(),
            worktree_list_command: None,
            stub_prefix: "ripr agent stub".to_string(),
            repair_suffix: String::new(),
            root_display: ".".to_string(),
            stub_routes: Vec::new(),
            repair_route: None,
            displaced_repair_route: None,
            gap_repair_route: None,
            repair_route_refusal: None,
            finding_routes_withheld: false,
        }
    }

    /// Withhold the JSON `finding_routes` projection for a subject the
    /// navigation commands cannot replay (#11976).
    pub(crate) fn with_finding_routes_withheld(mut self) -> Self {
        self.finding_routes_withheld = true;
        self
    }

    /// Whether the JSON `finding_routes` projection is withheld (#11976).
    pub(crate) fn finding_routes_withheld(&self) -> bool {
        self.finding_routes_withheld
    }

    /// Carry the check pipeline's stub-route decision to the renderer.
    pub(crate) fn with_stub_routes(mut self, stub_routes: Vec<StubRoute>) -> Self {
        self.stub_routes = stub_routes;
        self
    }

    /// Carry the check pipeline's repair-route outcome to the renderer
    /// (#8729): a route prints the start command, a refusal prints the
    /// advisory naming why, and silence prints nothing.
    pub(crate) fn with_repair_route_outcome(mut self, outcome: CheckRepairRoute) -> Self {
        match outcome {
            CheckRepairRoute::Route(route) => self.repair_route = Some(route),
            CheckRepairRoute::GapRoute(route) => self.gap_repair_route = Some(route),
            CheckRepairRoute::Refused(refusal) => self.repair_route_refusal = Some(refusal),
            CheckRepairRoute::Silent => {}
        }
        self
    }

    /// The named refusal for the check screen's selected finding, when the
    /// pipeline computed one (#8729).
    pub(crate) fn repair_route_refusal(&self) -> Option<&RepairRouteRefusal> {
        self.repair_route_refusal.as_ref()
    }

    /// The repair route for `finding_id`, when one was computed for that
    /// finding.
    pub(crate) fn repair_route_for(&self, finding_id: &str) -> Option<&RepairRoute> {
        self.repair_route
            .iter()
            .chain(self.displaced_repair_route.iter())
            .find(|route| route.finding_id == finding_id)
    }

    /// Carry the start of the gap the selected finding leads ahead of (#21212).
    pub(crate) fn with_displaced_repair_route(mut self, route: Option<RepairRoute>) -> Self {
        self.displaced_repair_route = route;
        self
    }

    pub(crate) fn displaced_repair_route(&self) -> Option<&RepairRoute> {
        self.displaced_repair_route.as_ref()
    }

    /// The gap-bound repair route for `finding_id`, when one was computed.
    pub(crate) fn gap_repair_route_for(&self, finding_id: &str) -> Option<&GapRepairRoute> {
        self.gap_repair_route
            .as_ref()
            .filter(|route| route.finding_id == finding_id)
    }

    /// The gap-bound `ripr agent repair` start (#9103): the canonical gap and
    /// the diff base replace the seam identity, then `--root` as `repair`.
    pub(crate) fn gap_repair_command(&self, route: &GapRepairRoute) -> String {
        format!(
            "ripr agent repair --gap-id {} --base {}{} --phase before",
            shell_arg(&route.gap_id),
            shell_arg(&route.base),
            self.repair_suffix
        )
    }

    /// The commit step that must precede the gap-bound start when check
    /// analyzed uncommitted production edits (#10698): the start refuses
    /// while tracked production files differ from HEAD.
    pub(crate) fn gap_repair_prerequisite(&self, route: &GapRepairRoute) -> Option<String> {
        route.commit_prerequisite(&self.root_display)
    }

    /// The commit step that must precede the seam start when the tree holds
    /// an uncommitted production change the start refuses (#13636).
    pub(crate) fn repair_prerequisite(&self, route: &RepairRoute) -> Option<String> {
        route.commit_prerequisite(&self.root_display)
    }

    /// The `ripr repair` start for one seam identity. Repair reads the live
    /// tree at the bound root, so unlike explain/context it carries no
    /// diff scope: the item comes first, then `--root`.
    pub(crate) fn repair_command(&self, seam_id: &str) -> String {
        format!("ripr repair {}{}", shell_arg(seam_id), self.repair_suffix)
    }

    /// The stub-route decision for `finding_id`, when one was computed for
    /// that finding.
    pub(crate) fn stub_route_for(&self, finding_id: &str) -> Option<&StubRouteDecision> {
        self.stub_routes
            .iter()
            .find(|route| route.finding_id == finding_id)
            .map(|route| &route.decision)
    }

    pub(crate) fn explain_command(&self, selector: &str) -> String {
        format!("{} {}", self.explain_prefix, shell_arg(selector))
    }

    /// The `check --format agent` drill-in (#13157): the same scope-bound
    /// prefix with the compact explain format inserted before the selector,
    /// so an agent following the printed `next=` command stays on the
    /// compact surface instead of silently switching to verbose human
    /// output. The human navigation keeps the flag-free
    /// [`explain_command`](Self::explain_command).
    pub(crate) fn explain_command_compact(&self, selector: &str) -> String {
        format!(
            "{} --format agent {}",
            self.explain_prefix,
            shell_arg(selector)
        )
    }

    pub(crate) fn context_command(&self, selector: &str) -> String {
        format!("{} --at {}", self.context_prefix, shell_arg(selector))
    }

    /// The one-step `ripr agent stub` route from a finding location to a
    /// runnable test (#5355). It reads the working tree at the same root.
    /// `kind` is the finding's probe family, so the stub targets the seam
    /// the finding reported when its line holds several (#5471).
    /// `was` is the old condition the stub's inputs depend on (#21814).
    pub(crate) fn stub_command(
        &self,
        file: &str,
        line: usize,
        kind: &str,
        was: Option<&str>,
    ) -> String {
        format!(
            "{} --at {} --kind {}{}",
            self.stub_prefix,
            shell_arg(&format!("{file}:{line}")),
            shell_arg(kind),
            stub_was_args(was)
        )
    }

    /// [`Self::stub_command`] for a seam `--at` cannot pick out of its line.
    pub(crate) fn stub_seam_command(&self, seam_id: &str, was: Option<&str>) -> String {
        format!(
            "{} --seam-id {}{}",
            self.stub_prefix,
            shell_arg(seam_id),
            stub_was_args(was)
        )
    }

    /// The manual stub route MCP refusal guidance prints (#11622).
    pub(crate) fn agent_stub_refusal_command(
        &self,
        stub_route: Option<&(String, usize, &str)>,
        stub_seam_id: Option<&str>,
        was: Option<&str>,
    ) -> Option<String> {
        match (stub_route, stub_seam_id) {
            (Some(_), Some(id)) if shell_safe_token(id) => Some(self.stub_seam_command(id, was)),
            (Some((file, line, family)), None) if shell_safe_token(file) => {
                Some(self.stub_command(file, *line, family, was))
            }
            _ => None,
        }
    }

    /// The `ripr check --json` command that lists finding ids for the same
    /// scope (root, base or diff, `--worktree`, mode), so a selector miss
    /// recovers against the analysis it asked about. Only meaningful for a
    /// fresh scope: `ripr check` has no `--from`.
    pub(crate) fn list_command(&self) -> String {
        format!("{} --json", self.list_prefix)
    }

    /// The `ripr check` rerun that reads the working tree with this run's
    /// root, explicit base, file scope and mode, for a repair that changes
    /// what the working tree holds (#20830). `None` when the run's inputs are
    /// unknown (library rendering).
    pub(crate) fn worktree_list_command(&self) -> Option<&str> {
        self.worktree_list_command.as_deref()
    }

    /// The analyzed root as the printed commands spell it.
    pub(crate) fn root_display(&self) -> &str {
        &self.root_display
    }

    /// The `ripr check --format human-full` command for the same scope, where
    /// `explain` sends a reader for the full preview actionability record it
    /// trims (#18348). Like [`list_command`](Self::list_command) it re-runs
    /// the original scope, since `ripr check` has no `--from`.
    pub(crate) fn full_record_command(&self) -> String {
        format!("{} --format human-full", self.list_prefix)
    }
}

/// The drill-in guidance the human surfaces print (#4321). The block must
/// never vanish silently: every check, including a `--worktree` run without
/// an artifact, prints sibling commands that replay its own input identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FindingDrillIn {
    /// Copy-pasteable `ripr explain` / `ripr context` commands that preserve
    /// this run's input identity (`--worktree` included).
    Commands(FindingNavigation),
}

/// Build sibling commands that preserve the input identity needed to replay a
/// finding. An artifact is authoritative for its diff source; otherwise the
/// explicit diff or base is carried forward.
pub(crate) fn finding_navigation(
    input: &CheckInput,
    artifact_path: Option<&Path>,
    mode_explicit: bool,
) -> FindingNavigation {
    finding_navigation_with_worktree(input, artifact_path, mode_explicit, false)
}

/// [`finding_navigation`] for a run that may have analyzed the working tree:
/// `worktree` carries `--worktree` forward so the drill-in commands see the
/// same uncommitted edits as the check that listed the finding.
pub(crate) fn finding_navigation_with_worktree(
    input: &CheckInput,
    artifact_path: Option<&Path>,
    mode_explicit: bool,
    worktree: bool,
) -> FindingNavigation {
    let args = navigation_args(input, artifact_path, mode_explicit, worktree);
    // `ripr check` has no `--from`: the listing always re-runs the original
    // scope, even when the drill-in commands replay a written artifact.
    let list_args = navigation_args(input, None, mode_explicit, worktree);
    FindingNavigation {
        explain_prefix: format!("ripr explain {args}"),
        context_prefix: format!("ripr context {args}"),
        list_prefix: format!("ripr check {list_args}"),
        worktree_list_command: Some(format!(
            "ripr check {}",
            navigation_args(input, None, mode_explicit, true)
        )),
        stub_prefix: format!(
            "ripr agent stub --root {}",
            shell_arg(&bound_root(&input.root.display().to_string()))
        ),
        repair_suffix: format!(
            " --root {}",
            shell_arg(&bound_root(&input.root.display().to_string()))
        ),
        root_display: bound_root(&input.root.display().to_string()),
        stub_routes: Vec::new(),
        repair_route: None,
        displaced_repair_route: None,
        gap_repair_route: None,
        repair_route_refusal: None,
        finding_routes_withheld: false,
    }
}

/// A `--diff`, `--from` or `--perl-facts` input resolves against the process
/// working directory, independently of `--root`, so a drill-in pasted from another
/// directory would read a different file (or none). The stdin sentinel `-`
/// stays as typed.
fn bound_input_file(path: &Path) -> String {
    if path == Path::new("-") {
        return "-".to_string();
    }
    root_path_display(&bound_root_path(path))
}

fn navigation_args(
    input: &CheckInput,
    artifact_path: Option<&Path>,
    mode_explicit: bool,
    worktree: bool,
) -> String {
    // The drill-in is pasted after the listing, often from another directory,
    // so it names the repository the check resolved, not the typed relative
    // spelling (#3948).
    let mut args = vec![format!(
        "--root {}",
        shell_arg(&bound_root(&input.root.display().to_string()))
    )];

    if let Some(artifact_path) = artifact_path {
        args.push(format!(
            "--from {}",
            shell_arg(&bound_input_file(artifact_path))
        ));
    } else if let Some(diff_file) = input.diff_file.as_deref() {
        args.push(format!(
            "--diff {}",
            shell_arg(&bound_input_file(diff_file))
        ));
    } else {
        if let Some(base) = input.base.as_deref() {
            args.push(format!("--base {}", shell_arg(base)));
        }
        if worktree {
            args.push("--worktree".to_string());
        } else if input.git_candidate.is_none() {
            // All live CLI siblings default to the dirty worktree. A command
            // for committed input must therefore carry its explicit source.
            args.push("--committed".to_string());
        }
    }

    // #9340: a scoped check of an oversized diff must print drill-ins that
    // re-analyze the same files. `ripr check` already accepts these flags;
    // explain/context parse the same patterns. Quote each value the way
    // `--root` and `--diff` are quoted so a glob or space pastes as one arg.
    for include in input.scope.include() {
        args.push(format!("--path {}", shell_arg(include)));
    }
    for exclude in input.scope.exclude() {
        args.push(format!("--exclude {}", shell_arg(exclude)));
    }

    if mode_explicit || input.mode != Mode::Draft {
        args.push(format!("--mode {}", shell_arg(input.mode.as_str())));
    }
    if !input.include_unchanged_tests {
        args.push("--no-unchanged-tests".to_string());
    }
    if let Some(perl_facts_path) = input.perl_facts_path.as_deref() {
        args.push(format!(
            "--perl-facts {}",
            shell_arg(&bound_input_file(perl_facts_path))
        ));
    }
    if let Some(suppression_policy) = input.suppression_policy.as_deref() {
        args.push(format!(
            "--suppression-policy {}",
            shell_arg(&suppression_policy.display().to_string())
        ));
    }

    args.join(" ")
}

#[cfg(test)]
mod tests;
