# RIPR-SPEC-0318: Pilot next steps name the dirty-target precondition and the continue command

Status: proposed

Owner: product / output

Created: 2026-10-22

Linked proposal:

- None yet

Linked ADRs:

- None yet

Linked plan:

- None yet

Linked issues:

- #3896 (the documented repair step needs a command the user can run)
- #9553 (an index-only difference needs the same precondition)
- #10037 (share the target observation across human summaries)
- #16381 (a dirty production premise makes the printed start refuse)
- #16409 (pilot JSON withholds a start its premise refuses)

Linked PRs:

- #8520

Support-tier impact:

- No tier change. The pilot's next-step text is human copy/paste guidance, not
  a new oracle kind, strength, class, relation reason or limitation kind.
- Claim boundaries remain governed by
  [support tiers](../status/SUPPORT_TIERS.md).

Policy impact:

- Register this spec in `.ripr/traceability.toml`.
- No schema version bump. Rules 1 to 3 change terminal and Markdown
  next-step prose only. Rule 4 adds the `next.repair_start_premise` object
  to the pilot summary JSON and makes `next.repair_command` `null` when that
  premise blocks the start; the field is additive and the schema version
  stays `0.4`. Its `state` values are registered in
  `policy/output_contracts.txt` (`pilot_repair_start_state`).

## Problem

`ripr pilot` printed `Next, in order: 1. ripr agent repair ... --phase before`
for a repository with uncommitted edits to a production file. When the repair
targets an inline `#[cfg(test)]` module in that file, the repair start refuses
it (`require_inline_target_at_head`: the target must match HEAD), after pilot
had already written its workflow files. The last step also told the user to
run an `--attempt ... --phase after` command, while step 1 prints
`ripr continue --attempt ...`.

## Behavior

### Rule 1: dirty inline-target precondition

When the top seam's repair targets an inline test module and that target
file differs from HEAD in the index or the worktree, the terminal next steps
start with one line before step 1: if the target file has uncommitted edits,
commit or stash them, because the repair start refuses a target that differs
from HEAD. The decision reads the target file's own state through the edit
cage's `inline_target_is_uncommitted` (the predicate the repair start's
baseline capture agrees with), not pilot's worktree-diff change state, so a
staged-only difference (index differs, worktree matches the index, pilot sees
no change) prints the line too. A target at HEAD, and a `tests/` target, print
no such line, because the refusal does not apply to them. The predicate fails
open (no line) whenever the answer is not positively established, leaving the
repair start's own refusal authoritative.
In particular, an unborn HEAD or a root below the Git top-level prints no
precondition line: the repair start refuses those roots itself. A clean target
also prints no line when another file is dirty and the current change carries
`working_tree=true`.

The pilot command observes the inline target once and shares the answer between
the terminal and saved Markdown summary. Rendering both surfaces must not repeat
the Git probes; their wording remains unchanged.

When pilot observed the start's dirty premise (Rule 3), a dirty target the
path commit records safely is named by Rule 3's commit step instead of this
line, even when the premise names no other file, so the terminal, the
Markdown and the JSON print the same commit.

### Rule 2: continue command

The terminal's final step and the Markdown summary's repair introduction name
the `continue --attempt ...` command that step 1 prints, not an `--attempt ...
--phase after` spelling that step 1 never prints.

### Rule 3: dirty production premise names the commit first

When the top seam offers a repair start (the existing `repair_start_command`
gate; a run that prints no start spawns no probe), the pilot renderer asks the
before phase's own policy-free dirty-premise preflight once, through
`app::seam_start_premise` (which calls
`app::repair_attempt::seam_start_dirty_premise`, the check the start applies
before it refuses with "ripr repair needs your source changes committed first
... Nothing was started"), and shares the answer
between both human surfaces. The preflight compares tracked files with HEAD as
`git diff HEAD` does: a staged or unstaged edit is dirty, while an index-only
difference whose worktree copy matches HEAD is not. It reports production
files only, relative to the analyzed root (`../...` outside it).

1. **Unreadable premise.** No start is shown. Both surfaces print `ripr
   check`'s advisory for the same state: `no repair start offered: could not
   validate the prerequisites for the repair start; inspect the current
   workspace and rerun `ripr check``.
2. **Dirty premise at a root that is not the exact Git top-level**
   (`exact_git_top_level_above`, the attempt's own root check). The start
   refuses ("attempt root ... is not the exact Git top-level") whatever is
   committed, so no commit step and no start are shown. This includes a
   nested Cargo project the enclosing package does not claim, whose dirty
   files all sit inside the root: check's top-level gate keeps that root
   (#15488), but the attempt does not, so an in-root commit cannot clear it. Both surfaces print `ripr check`'s
   subdirectory advisory: `no repair start offered: this root is not the
   exact Git top-level (<top>), and a repair attempt starts only there; ...`.
   The terminal prints it as `repair this gap: <advisory>` and as the only
   line under `Next:`.
3. **Dirty premise, every file inside the root.** The terminal prints, ahead
   of `repair this gap:`,

   ```text
   commit your production change first (the repair start refuses to begin while it is uncommitted): git -C <root> --literal-pathspecs commit -m "<message>" -- <files>
   ```

   and, between `Next, in order:` and step 1,

   ```text
   Before step 1, commit your production change (the repair start refuses to begin while it is uncommitted):
      git -C <root> --literal-pathspecs commit -m "<message>" -- <files>
   ```

   The Markdown summary introduces its next-command block with "Commit your
   production change first (...)" and lists the commit before the start. The
   command is the shared `commit_prerequisite_command` spelling `ripr check`
   prints for the same state (#13636). Its files are every file the preflight
   reports, followed by a held inline target that the preflight skipped, each
   named once. It replaces the Rule 1 line when both apply.
4. **Dirty premise naming a file outside the root.** Such a path (`../...`)
   exists only below the Git top-level, where the attempt refuses. This
   includes a nested Cargo project the enclosing package does not claim:
   check's top-level gate keeps that root (#15488), but the attempt does not.
   Pilot prints no copyable command naming a path outside the analyzed root,
   and no in-root-only commit as if it cleared the premise. It withholds the
   start with check's subdirectory advisory, naming the exact Git top-level,
   as in case 2.

A clean premise prints no commit step and takes check's own subdirectory
gate (`enclosing_git_top_level_above`). A plain subdirectory root withholds
the start with check's subdirectory advisory, as check does. A standalone
nested Cargo project keeps the start, as check does, although the attempt
still refuses it there; that check-side policy is tracked separately
(#16428).

A committed change adds no step. The preflight defers a dirty test-surface
file to the start's exact surface check, and pilot then asks that check
itself (`seam_start_surface_refusals`, #16519) with the same calls in the
same order the before phase makes: the selected external test file when it
differs from HEAD (#15265), then every tracked dirty path the packet's own
edit-cage policy does not allow (a test file outside the packet's surface,
a symlink, an oversized or unreadable file). Each file it names joins the
commit step after the preflight's files, so the printed commit clears both
refusals. When any committed file is a test file the step reads "commit
your change" rather than "commit your production change"
(`commit_step_subject`). A failure of that check offers no start, as an
unreadable preflight does. Pilot names every production file the preflight
reports, including one it did not rank (a dirty `Cargo.toml` inside the
root), because the start refuses over each of them. The refusal itself is unchanged; Rule 4 states what the
pilot summary JSON carries for the same observation.

The premise names every dirty production file the start refuses over
(#16408): a deleted tracked file outside the test surface, and a dirty file
carrying an inline `#[cfg(test)]` module other than the held inline target,
are named as any dirty production file is. The held target is excluded from
the premise because pilot and check report it separately and merge it into
the commit. Running the printed commit therefore clears the start's
dirty-premise refusal. The before phase's own early preflight, and its
refusal text, are unchanged: it still defers those two kinds of path to the
exact check, so a start run before the commit can name only part of the set.
Symlinks, oversized and unreadable files still defer in the preflight, and
the exact surface check above names them instead (#16519); that check stays
the authority.

### Rule 4: the pilot summary JSON reads the same premise

`render_pilot_summaries` observes the premise once
(`observe_repair_start`: the held inline target, then the Rule 3 preflight)
and renders `pilot-summary.json`, `pilot-summary.md` and the terminal from
that one answer. `--format json` prints the same document the run saves.
When the top seam has a repair start, `next.repair_start_premise` is written
ahead of `next.repair_command`:

- `no_known_block`: neither the preflight nor the exact surface check names
  a file, and no held inline target differs from HEAD. `repair_command`
  carries the start, as before. It is still not a clean claim: the start
  can refuse for reasons outside the dirty premise (for example its ignore
  rules), which the before phase reports itself.
- `commit_required`: the start refuses until `files` are committed. These
  are the Rule 3 files (the preflight's, then the exact surface check's),
  then a held inline target that differs from HEAD,
  each once; a held target alone is enough. No listed file has a Rule 5
  hazard (otherwise the state is `path_commit_unsafe`).
  `commit_prerequisite_command` is the shared commit the human surfaces
  print for Rule 3 (spelled the same way for a target alone),
  `withheld_repair_command` is the start, and `repair_command` is `null`.
- `path_commit_unsafe`: Rule 5. `files` names the files no path commit
  records safely, there is no commit, `repair_command` is `null`,
  `advisory` is the line the human surfaces print and `inspect_command` is
  the read-only inspect command.
- `start_withheld`: Rule 3 cases 2 and 4 and a line-breaking held target,
  where no printed commit clears the refusal. `advisory` is the line the
  human surfaces print, and `repair_command` is `null`.
- `premise_unknown`: Rule 3 case 1 (the preflight could not be read). It is
  never reported as `no_known_block`; `advisory` carries check's advisory and
  `repair_command` is `null`.
- `not_observed`: a library render that did not ask the premise. The start
  stays in `repair_command`, and the state makes no clean claim. The
  `ripr pilot` command always observes.

A top seam with no repair start writes no `repair_start_premise`, and the
partial (timeout) summary is unchanged. `ripr agent status` never offers
`withheld_repair_command` as runnable. For a withholding state its
`next_command` is `null`, and the `pilot_repair_start_premise_withheld`
warning repeats pilot's reason. For `commit_required` that is the commit
prerequisite, then a pilot rerun that records the start. The files may have
changed since pilot ran, so status rechecks the recorded `files` with one
read per file (`safe_paths_differing_from_head`). It echoes the commit only
while the path-commit law still finds no hazard, and only over the files
that still differ from HEAD; a later unstaged edit keeps the commit. Both
forms name the pilot rerun for the selected root. It rebuilds the commit from the current
root and those files with `commit_prerequisite_command`, so the command
and the check name the same files. Otherwise (every file committed or
reverted since, a hazard, or a check that cannot run) it names a pilot
rerun and no commit. `no_known_block`
and `not_observed` keep the start in `repair_command`, which status repeats
as before.

### Rule 5: a path commit never replaces staged work

`git commit -- <paths>` records each listed path's worktree copy (checked
with git). For a file whose staged copy differs from its worktree copy and
from HEAD (`git status` `MM` or `AM`), the commit replaces the staged work
with the worktree copy. When the worktree copy matches HEAD (an index-only
change), it commits nothing for that path. For an untracked file it fails
with "pathspec did not match". An added file whose staged copy equals its
worktree copy (`A`) commits correctly. The entry mode is part of the copy:
the commit records the worktree's executable bit when `core.filemode` is
true and HEAD's mode (`100644` for a new file) when it is false, so a
staged `git add --chmod=+x` over the worktree's bytes is lost (checked with
git 2.43, both settings). An intent-to-add entry (`git add -N`, status
`.A`) stages nothing; its commit records the worktree copy, so it is not a
hazard. A file staged empty and then edited (`AM`) still is. A worktree
edit Git hides (`--skip-worktree`) prints no status record, and the commit
says "nothing to commit"; a path whose status is silent while its worktree
blob differs from the index is `unverified`. That also covers
`--assume-unchanged`, whose path commit records the worktree copy although
status cannot vouch for it. A listed file in none of HEAD, the index or the
worktree fails the commit ("pathspec did not match") and is `unverified`.

The edit cage reads each path's HEAD, worktree and index copies once
(`path_copies`, with their modes and the intent-to-add flag from
`git --no-optional-locks status --porcelain=v2` and `core.filemode`) and
reports a `PathCommitHazard`: `staged_differs`,
`untracked`, or `unverified` when the copies cannot be read. The held inline
target uses `inline_target_uncommitted`, from the same probes as
`inline_target_is_uncommitted`. Every premise file uses
`path_commit_hazards`, asked inside `seam_start_premise` so it is part of
the one observation. When any file the commit would name has a hazard, no
pilot surface prints that commit or a runnable start. The terminal
(`repair this gap:` and the only `Next:` line) and the Markdown print

```text
no repair start offered: no commit ripr can print records your files as they are: `<file>` has staged changes that differ from its working copy (a commit naming it would replace them with the working copy); inspect them with `git -C <root> --literal-pathspecs diff --cached -- <files>`, then commit, add or unstage them yourself and rerun `ripr pilot`
```

Each file gets its own reason. An untracked file "is untracked (a commit
naming it would fail)". When every file is untracked the inspect command
is `git -C <root> --literal-pathspecs status --short --untracked-files=all
-- <files>`, and for a mix of untracked and staged files it is `git -C
<root> --literal-pathspecs status -v --untracked-files=all -- <files>`
(`--untracked-files=all` names an untracked file even under
`status.showUntrackedFiles=no`), which prints the staged diff and names the untracked
files. The JSON
reads `path_commit_unsafe`. Pilot never writes the index. `ripr check`
(seam and gap routes) and the editor apply the same check through the shared
`app::path_commit_unsafe` refusal (#16518): neither prints the commit or the
start, both name the same reasons and inspect command, and check's advisory
ends "rerun `ripr check`".

The direct before-phase refusal for both seam and gap starts uses that same
hazard observation (#16518). An old start command cannot bypass the safety
decision: if any dirty premise file is unsafe or unverified, the refusal
names the shared reason and read-only inspect command, prints no example
path commit or runnable retry start, and leaves the index and working copy
unchanged. Ordinary unstaged edits and staged-equals-worktree edits retain
their commit-first recovery. This applies both before inventory/snapshot
loading and at the later exact edit-surface check.

This changes advice for an existing dirty-premise refusal, not the start's
admission rule. An index-only edit to a production file outside the selected
external test target, whose worktree copy matches HEAD, is outside that
working-tree premise. When the existing seam-start checks admit it, the start
still reaches `awaiting_edit` and preserves the staged blobs, modes and working
copy without suggesting a path commit.

A merge, cherry-pick or revert in progress (`MERGE_HEAD`, `CHERRY_PICK_HEAD`
or `REVERT_HEAD`, read with `rev-parse --git-path`, with no rebase state)
blocks every path commit at once (#16440). Git 2.43 refuses a path commit
during a merge or cherry-pick, and during a conflicted revert the path
commit succeeds but clears `REVERT_HEAD`. The state is `path_commit_unsafe`
for every file, and the advisory names the operation once:

```text
no repair start offered: no commit ripr can print records your files as they are: a merge is in progress (Git refuses a commit naming files until it is finished); finish it with `git merge --continue` or abort it with `git merge --abort`; inspect them with `git -C <root> status`, then finish or abort the merge and rerun `ripr pilot`
```

A rebase stop (edit or conflicted pick) keeps the commit step, because Git
records a path commit there and keeps the rebase state. That holds only
while no merge or pick marker exists beside the rebase state; ripr reads
them in the order of Git's own partial-commit guard:
- A `MERGE_HEAD` is a merge (for example `git rebase -r` stopped on a
  conflicted merge, "during a merge").
- A `CHERRY_PICK_HEAD` is a rebase when it equals `REBASE_HEAD` under
  `rebase-merge` ("during a rebase"), and a cherry-pick otherwise ("during a
  cherry-pick"; measured with Git 2.43 on #16440).
- A revert begun at a rebase stop still blocks.

The state is then `path_commit_unsafe` and names that operation. Markers or
a present head that cannot be read leave every file unverified. `a_merge_cherry_pick_or_revert_in_progress_prints_no_path_commit`
pins check, pilot (terminal, Markdown, JSON) and agent-status replay for a
real conflicted merge, cherry-pick and revert, with ordinary and rebase
edit-stop controls, and that the marker and the staged resolution are
untouched. It also covers a conflicted `git cherry-pick` at a rebase edit
stop and a rebase pick that leaves `CHERRY_PICK_HEAD` equal to `REBASE_HEAD`.
In both, check, the pilot terminal and pilot JSON print no commit and name
the operation, and Git refuses the path commit the earlier classifier
printed. The edit-cage unit test `operation_markers_decide_the_path_commit_operation`
pins the order (merge under a rebase, `rebase-apply` with equal heads, a
stop with no `REBASE_HEAD`, unreadable heads).

## Required Evidence

- `pilot_next_steps_name_the_dirty_target_precondition_only_when_it_applies`
  pins, against a real repository fixture, the line's presence and its position
  between the heading and step 1 for a worktree-dirty and for a staged-only
  inline target (the latter with a `NoChange` current change), its absence at
  HEAD (including `working_tree=true` with another dirty file), for a `tests/`
  target, for an unborn HEAD, and below the Git top-level, and the step 3 wording.
  It compares shared and standalone rendering byte-for-byte and counts actual
  bounded subprocess spawns: five for a committed inline target, two for an
  unborn HEAD, one for a subdirectory root, and zero for a `tests/` target.
  Two standalone renders require twice those counts.
- The `spec_0237` summary helper compares shared and standalone Markdown and
  requires zero Git spawns for its `root = "."` fixtures.
- `generated_workflow_replay_prints_only_runnable_next_steps` keeps the
  Markdown summary free of a placeholder command that cannot run as printed.

- `pilot_names_the_commit_step_before_a_repair_start_that_would_refuse`
  (`crates/ripr/tests/check_repair_agree.rs`) runs the built binary on a
  committed control, an unstaged and a staged production edit, and a dirty
  test file only. The commit step precedes the repair start in the terminal and
  the Markdown summary exactly when the printed start refuses. Its `-C` value
  is the root, and its files equal the refusal's exact `Uncommitted:` set. In
  the unstaged case, running the printed commit lets the printed start begin.
- `pilot_commit_step_merges_the_dirty_inline_target` covers a dirty inline
  target merged, once, into the commit for another dirty production file.
  Running that commit lets the start begin.
- `commit_step_names_deleted_and_inline_test_files_the_start_refuses_over`
  covers a deleted file with and without another dirty file, and a dirty
  inline-test file that is not the target beside a dirty plain file: pilot's
  and check's commit name the whole set, running it lets the printed start
  begin, and the same files committed print no commit step (#16408).
- `pilot_at_a_subdirectory_root_prints_no_commit_step_and_no_runnable_start`
  covers five cases. A subdirectory root with a dirty sibling outside it only;
  the same root with dirty files on both sides; both sides dirty at a nested
  Cargo project the enclosing package does not claim; and that nested project
  with only its in-root file dirty (no `../` path); and a clean plain
  subdirectory root. In each, neither
  surface prints a commit step or a runnable start, both print check's
  subdirectory advisory, and the start itself refuses there.
- `pilot_premise_probe_runs_only_when_a_repair_start_is_printed`
  (`crates/ripr/src/output/pilot/tests.rs`) counts Git spawns. A seam with no
  start keeps zero spawns with the probe enabled; a seam with a start pays
  for exactly one probe, shared by both surfaces.
- `pilot_json_withholds_a_repair_start_its_premise_refuses`
  (`crates/ripr/tests/check_repair_agree.rs`) runs the built binary on a
  committed control; a dirty selected test file, a dirty test file outside
  the packet's surface and an oversized dirty file (#16519); an unstaged and
  a staged production edit; and a staged selected inline target (index equal
  to the worktree) with an empty preflight. In each case JSON stdout equals
  the saved `pilot-summary.json` and the human run saves the same `next`
  block. The committed control reads `no_known_block`, keeps the terminal's
  start in `repair_command`, and that start begins. Blocked cases give a `null`
  `repair_command`, the terminal's start as `withheld_repair_command`, and
  the files and `-C` root of the commit the human surfaces print. That start
  refuses, and after running the JSON's commit it begins.
- `pilot_never_prints_a_commit_over_a_staged_inline_target` covers an `MM`
  inline target alone and beside another dirty file, an index-only target
  alone and beside another dirty file, and an unstaged target beside another
  production file that is `MM`. Each reads `path_commit_unsafe`, naming the
  unsafe file, with no commit and no runnable start on any surface. The
  terminal and Markdown name the same staged diff and advisory, and
  `git rev-parse :<file>` is unchanged after both runs.
- `path_commit_is_unsafe_only_over_staged_work_the_worktree_lacks` and
  `a_new_file_path_commit_hazard_names_what_git_does`
  (`crates/ripr/src/edit_cage/mod.rs`) pin the hazard law, including `A`,
  `AM` and untracked new files.
- `direct_before_phase_refusals_preserve_staged_work` preserves both direct
  seam/gap refusal routes for a worktree-dirty production premise: ordinary
  unstaged and staged-equals-worktree edits retain commit-first advice, while
  staged-apart edits print only the safe inspect/recovery guidance.
- `index_only_production_keeps_admitted_start_and_staged_work` pins the valid
  seam start separately: with production restored to HEAD and distinct staged
  work, admission reaches `awaiting_edit`, prints no path commit and preserves
  every index blob/mode and the production worktree bytes under default,
  dangling and live diff orderfiles. The shared hazard-law unit control still
  identifies an explicitly proposed path commit over index-only work as unsafe.
- `pilot_json_never_calls_an_unreadable_premise_clean` (Unix) gives a
  dirty file name that breaks lines: `premise_unknown`, a `null`
  `repair_command`, and the advisory the terminal prints.
- `repair_start_gate_reads_each_observation_without_calling_unknown_clean`
  (`crates/ripr/src/output/pilot/render/complete.rs`) maps every
  observation, including `not_observed`, to its state.
- `merged_commit_files_adds_the_inline_target_once` and
  `is_outside_root_reads_only_parent_spellings`
  (`crates/ripr/src/output/pilot/render/complete.rs`) pin the merge, its
  dedupe, and the outside-root spelling.

## Non-Goals

- Changing pilot's current-change detection.
- Changing the pilot summary JSON beyond Rule 4.
- Changing the repair start's refusal or the `--edit-authorized` flow.

## Acceptance Examples

1. An inline-module repair target whose file is edited in the worktree or only
   staged: the terminal prints the commit-or-stash line before step 1.
2. A target at HEAD or a `tests/` target: the line is absent.
3. Step 3 reads "run the `continue --attempt ...` command that step 1
   prints".
4. A tracked production file edited (staged or not) while the repair start is
   offered: the commit command precedes the repair start on both surfaces.
5. The same edit under a subdirectory root: no commit command and no runnable
   start; check's subdirectory advisory instead.
6. A dirty file outside a nested standalone project root: no copyable
   command and no runnable start; check's subdirectory advisory instead.
7. A dirty file only inside a nested standalone project root: the same.
8. `ripr pilot --format json` with an uncommitted production file: `null`
   `next.repair_command`, and `next.repair_start_premise` with state
   `commit_required`, the commit and the withheld start.
9. A selected inline target, or another dirty production file, with a staged
   change its worktree copy does not carry: no commit and no start on any
   surface, only the staged diff.
10. An untracked new inline target: no commit and no start; the advisory
    says the file is untracked.

## Test Mapping

- `crates/ripr/src/output/pilot/tests.rs`:
  `pilot_next_steps_name_the_dirty_target_precondition_only_when_it_applies`.
- `crates/ripr/tests/check_repair_agree.rs`:
  `pilot_names_the_commit_step_before_a_repair_start_that_would_refuse`,
  `pilot_commit_step_merges_the_dirty_inline_target`,
  `pilot_at_a_subdirectory_root_prints_no_commit_step_and_no_runnable_start`,
  `commit_step_names_deleted_and_inline_test_files_the_start_refuses_over`,
  `pilot_json_withholds_a_repair_start_its_premise_refuses`,
  `pilot_json_never_calls_an_unreadable_premise_clean`,
  `pilot_never_prints_a_commit_over_a_staged_inline_target`.
- `crates/ripr/src/output/pilot/tests.rs`:
  `pilot_premise_probe_runs_only_when_a_repair_start_is_printed`.
- `crates/ripr/src/output/pilot/render/complete/start_step_tests.rs`:
  `merged_commit_files_adds_the_inline_target_once`,
  `is_outside_root_reads_only_parent_spellings`,
  `repair_start_gate_reads_each_observation_without_calling_unknown_clean`.

## Implementation Mapping

- `crates/ripr/src/output/pilot/render/complete.rs`: `render_pilot_terminal_with_target`,
  `render_pilot_summary_md_with_target`,
  `render_pilot_summaries`, `observe_repair_start`, `RepairStartGate`,
  `PilotRepairStartState`, `push_repair_start_premise_json`,
  `HeldInlineTarget`, `unsafe_commit_step`,
  `repair_start_prerequisite`, `commit_step_command`,
  `merged_commit_files`, `is_outside_root`,
  `uncommitted_inline_target`, `dirty_target_precondition`.
- `crates/ripr/src/cli/commands/pilot.rs`: the complete pilot summary writes,
  asking the renderer to observe the premise.
- `crates/ripr/src/app/navigation.rs`: `SeamStartPremise`,
  `seam_start_premise`, `commit_prerequisite_command`.
- `crates/ripr/src/output/pilot/commands.rs`: `repair_inline_target_file`.
- `crates/ripr/src/edit_cage/mod.rs`: `inline_target_is_uncommitted`,
  `inline_target_uncommitted`, `UncommittedInlineTarget`,
  `PathCommitHazard`, `path_copies`, `path_commit_hazards`,
  `path_commit_unsafe`.
- `crates/ripr/src/app/repair_attempt/mod.rs`: `seam_start_dirty_premise`.
- `crates/ripr/src/app/agent_status.rs`: `pilot_withheld_repair_start`
  (the withheld-premise warning; `pilot_repair_command` reads only
  `next.repair_command`).
- `crates/ripr/src/edit_cage/mod.rs`: `enclosing_git_top_level_above`,
  `exact_git_top_level_above`.

## Metrics

- `unit_test_pass_rate`: the pilot next-step test above is a required Rust
  test; a failure blocks merge.
