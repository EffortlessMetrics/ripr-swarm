# RIPR-SPEC-0083: Check No-Scope Disclosure

Status: proposed

Owner: product / swarm

Created: 2026-06-12

Linked proposal:

- None yet

Linked ADRs:

- None yet

Linked plan:

- None yet

Linked issues:

- #1111-adjacent — Silent empty result when `ripr check` is run with no scope

Linked PRs:

- None yet

Support-tier impact:

- No tier change. This spec adds advisory disclosure output when `ripr check`
  is invoked with no analysis scope. It does not promote any feature to a
  higher support tier, does not change pass/fail authority, and does not alter
  what the analyzer classifies.
- The disclosure is additive output only. Claim boundaries remain governed by
  the canonical ledger in [support tiers](../status/SUPPORT_TIERS.md).
- Empty-result semantics remain unchanged: "No probes found" still means the
  static analyzer found no mutation exposure probes. The no-scope case is
  additionally disclosed as "nothing was analyzed."

Policy impact:

- Register this spec in `policy/doc-artifacts.toml`.
- No new crates, binaries, dependencies, parsers, runtime executors, or LSP
  servers introduced by this spec.

## Problem

When a user runs bare `ripr check` (no `--diff` or `--base`), the tool
analyzes nothing but still prints:

```
No diff-derived mutation exposure probes found.
```

Exit code is 0. A new user reads this as "clean." This is the cardinal
"silence reads as clean" sin for the no-scope case. `ripr doctor` recommends
`ripr check --base origin/main`, but `check` itself gives no guidance, so the
most natural first command a new user types produces a falsely-reassuring empty
result.

This extends the #1111 honesty theme (an empty result that misleads) to the
no-scope case.

## Behavior

### Trigger conditions

The disclosure fires when ALL of the following are true:

1. The CLI `check` command was invoked.
2. No explicit analysis scope was provided: none of `--diff` or `--base`
   was given in the CLI arguments. `--mode` is a **speed tier** on the diff
   path, not a scope provider.
3. The result is empty (zero findings).
4. Nothing was actually analyzed: the producer outcome reports zero changed
   files (`analysis_outcome.counts.changed_file_count == 0`). A resolved
   default base that analyzed changed files is a real analyzed-empty result
   and does NOT trigger the disclosure, even though no scope flags were
   typed (#4012).

The guidance does NOT fire when:

- `ripr check --diff <file>` was given and that diff had 0 probes (real result).
- `ripr check --base origin/main` was given and produced 0 probes (real result).
- A bare `ripr check` resolved a default base and analyzed changed files
  with 0 probes (real analyzed-empty result, #4012).

In those cases the existing "No diff-derived mutation exposure probes found."
message is honest and correct. The repo-scoped format command
`ripr check --root . --format repo-exposure-md` uses `--format` (scope), not
`--mode` (speed), so it also suppresses the disclosure (it analyzes the whole
repo). It remains a valid explicit format, but the guidance itself recommends
the canonical whole-repository route `ripr pilot --root .` (owned by
`domain::next_action`): pilot writes the same repo-exposure artifacts, adds
seam ranking and a supported repair route, and runs without Git or a base.

Producer-declared `NoScope` is a different case from provided-scope
analyzed-empty (#13658). When `--diff` named a file that yielded zero changed
files (empty or unparseable unified diff), the producer reports an
`AnalysisOutcomeKind::NoScope` outcome: nothing was parsed or analyzed at all,
so a clean-looking empty result would mislead. The agent format must not claim
`done` for that outcome — it ends with
`stop=nothing was in scope; zero findings is not a clean result` — and the
GitHub format emits
`::warning title=ripr nothing analyzed::Nothing was in scope, so zero findings is not a clean result. ...`
instead of the `::notice title=ripr::No static exposure findings found`
all-clear. The provided-scope 0-probe bullets above keep the honest
"No diff-derived..." message and are unaffected by this warning.

### Scope detection

The CLI `check()` handler tracks a `scope_explicitly_provided` boolean,
initialised to `false`. It is set to `true` when `--diff` or `--base` is
parsed from the argv. `--mode` does NOT set this flag — it is a speed tier on
the diff path, not a scope provider. After running the analysis, if the flag is
still `false`, the result is empty, the format is not repo-scope, AND the
producer outcome reports zero analyzed changed files, `output.no_scope_provided`
is set to `true`. The renderers read this field. The analyzed-file discriminator
(#4012) is authoritative: what was actually analyzed outranks what was typed.

### Changes outside a nested analysis root

When the analysis root is nested below the Git work-tree top level and a
default-scope run (no `--diff`, `--base`, `--committed`, `--worktree` or
`--path`) finds changed files elsewhere in the repository, the fact is computed
once. If the root's own diff is empty, the next action names those files and the
`ripr check --root <top> --base <base>` rerun (#16956). The rerun carries the
base the files were listed against, because the nested root's own `ripr.toml`
(`[analysis] base_ref`) can pick a different base than the top level would; an
explicit `--base` keeps the default diff source. If the root's own diff was analyzed
(#17537), the human output prints a `Scope note:` line after the analysis
outcome saying that N file(s) changed elsewhere are outside the analysis root
and were not analyzed, with the same rerun (`human` and `human-full`), and the
all-clear headline and "none needed" next action are withheld in favor of the
narrower wording, because the result does not cover the whole diff. Other
formats print one stderr note with that fact. `--format agent` stdout also
carries one `scope=` line after the header (#19556):
`scope=partial|outside_root=N|files=<up to three names>[,+M]|rerun=<command>`
when the root's own diff was analyzed, and `scope=outside_root_only|...` when
it was not. In the file names and the rerun command, `\`, newline, carriage
return and `|` are written as `\\`, `\n`, `\r` and `\|` (and `,` as `\,` in a
file name), so the record stays one line and undoing those escapes gives the
value back. The JSON schema, GitHub and SARIF stdout are unchanged, and
`verify=` still reports `complete` for the root that was analyzed; the
`scope=` line is what says the diff was only partly covered. The `Analysis outcome`
wording is unchanged. Untracked files under the root do not count as the
root's own changes here.

### Human output

The empty-findings headline for a nothing-in-scope result is "Nothing to check:
no changed source file in a language ripr analyzes was available, so ripr
examined no behavior." It replaces "No findings: ripr checked no changed
behavior." (#11396); the note below carries the detail.

When the compared Git range is empty by construction (the base commit is
`HEAD` itself), the headline instead says "the diff against the comparison base
is empty (no changed files)", and the base-branch `Safe next action` prints
`ripr check --base HEAD~1` when `HEAD~1` resolves (#13036). The agent `stop=`
line and the JSON `canonical_next_action.stop.scope_route` name the same rerun
from the same decision (#14423), including a clone whose default base is
`origin/<branch>` at HEAD; an untracked or ignored source file omits the route,
and the machine formats still do not rescope. When that run was a committed
read that left uncommitted source unanalyzed (`--committed` on a dirty working
tree), all three surfaces print `ripr check --base HEAD~1 --committed`, because
`--base HEAD~1` alone reads the dirty working tree instead (#17001). A Git range that
changed files but no checkable behavior (for example only tests changed after the
feature commit) adds a hint to choose a base before the change. Neither changes
a verdict.

When the compared base already contains `HEAD` (a committed-history run whose
merge base is `HEAD` while the base tip is another commit: a branch behind its
base, or merged into it), the range is also empty by construction, and the
headline says "HEAD is already contained in the comparison base, so the diff
from their merge base is empty (no changed files)" instead of naming analyzed
languages (#14265). In a bare `ripr check`, whose scope-missing `Safe next
action` is rendered, that line names the base, says there is no diff, and gives
the two moves that can produce one: switch to the branch that has the change,
or `ripr check --base HEAD~1` when `HEAD~1` resolves (otherwise commit a
change). It does not suggest `--worktree`. An explicit `--base` and
`human-full` get the headline without a `Safe next action`, as for every other
empty range. One predicate
(`output::analyzed_revisions::head_is_contained_in_base`) feeds both lines;
unresolved commits and working-tree reads never establish it. JSON, GitHub and
SARIF wording is unchanged: they carry the merge base and head as fields.

When `no_scope_provided` is true, a note is appended after the
"No diff-derived mutation exposure probes found." line. The note names what
was actually established (#4012):

- When Git identifies the committed comparison as empty (HEAD equals the
  base or is its merge base), the headline explains that no files changed
  in that range (#17440). Bounded output for the default base omits the
  skipped-file note after the next action. Full output and explicit-base
  output retain the range note without the caveat.
- When a base was compared but only the analyzer's zero file count is known,
  the note names the compared base and explains which changes it can omit:

```
Note: `<base>...HEAD` has no analyzable changed files, so there was nothing to analyze. The compared base was `<base>`. Deleted files, submodule pointer changes and files ripr does not analyze are not counted, so this empty result does NOT mean no behavior changed.
```

  In the bounded human render the triage "Safe next action" below already
  names the compared range, so the note keeps only the caveat: `Note: deleted
  files, submodule pointer changes and files ripr does not analyze are not
  counted, so this empty result does NOT mean no behavior changed.` (#9922).

  The triage "Safe next action" likewise reads `no changed files were
  compared against `<base>`; edit a tracked source file or commit a change, then
  re-run`, because a plain rerun reads uncommitted tracked edits (#20297). When
  this run left such edits out (`--committed`), it reads `...; commit a change
  and re-run, or add `--worktree` to include uncommitted tracked edits` (#5258
  qualifies the remedy: the flag diffs tracked edits only) — the honest action
  is to change something, not to provide a scope.

- No established base at all: guidance names a placeholder for an existing
  base ref. It must not suggest `origin/main` when that ref may not exist:

```
Note: no analysis scope was provided — `ripr check` is diff-first. Run
`ripr check --base BASE` with BASE set to an existing ref to analyze your changes, or
`ripr pilot --root .` for whole-repository exploration. An empty result here
does NOT mean your changed behavior is covered.
```

The note is omitted entirely when changed files were analyzed (real
analyzed-empty result). The human note is additionally suppressed while
uncommitted working-tree edits are unanalyzed: the SPEC-0112 working-tree
note owns the guidance there, since its `--base` advice would exclude the
same edit. The note does not change the exit code or pass/fail status.

### JSON output (`--json`)

When `no_scope_provided` is true, an additive `scope_disclosures` array is
emitted after `findings`. It is absent when `no_scope_provided` is false,
except for a deletion-only Git range (#17931, below).
No schema version bump is required per the additive field policy in
[`docs/OUTPUT_SCHEMA.md`](../OUTPUT_SCHEMA.md).

No-scope example (no established base):

```json
"scope_disclosures": [
  {
    "scope_status": "no_scope_provided",
    "category": "no_scope_disclosure",
    "why": "no analysis scope provided; ripr check is diff-first; empty result does not mean changed behavior is covered; run ripr check --base BASE with BASE set to an existing ref or ripr pilot --root . for whole-repository exploration"
  }
]
```

Established-but-empty range example (#4012): the `why` names the compared
base instead of claiming no scope was provided:

```json
"scope_disclosures": [
  {
    "scope_status": "no_scope_provided",
    "category": "no_scope_disclosure",
    "why": "empty range: <base>...HEAD has no analyzable changed files; nothing was analyzed; deleted files, submodule pointer changes and files ripr does not analyze are not counted, so this does not mean no behavior changed"
  }
]
```

When changed files were analyzed (real analyzed-empty), `scope_disclosures` is absent.
The `why` string is advisory prose, not an identity or a stable machine key;
consumers use the structured `base` and `scope_status` fields instead.

Deletion-only Git range (#17931): when an explicit base's range only deletes
files, nothing is analyzed, so one entry with `scope_status`
`deleted_files_not_analyzed` and `category` `deleted_files_disclosure` names
the deleted-file count and first path. It is emitted only when the loader read
a Git range; a `--diff` file gets no entry. Consumers that filter on
`no_scope_provided` are unaffected. A deletion-only run with no scope
provided keeps `no_scope_provided` and names the deleted files in its `why`.

### Explicit base with an empty range (#9033)

An explicit `--base <ref>` counts as provided scope, so `no_scope_provided`
stays `false` and the `Note: no analysis scope was provided` guidance, the
`missing_scope` triage state and JSON `scope_disclosures` do not appear. The
human forms (bounded and `human-full`) still must not end on the bare
"No diff-derived static exposure probes found." line. When the analysis
outcome is `no_scope` with zero changed files, the loader read a Git range
(producer-backed `analyzed_revisions`; `--diff <file>` never does, even with a
retained `--base`), a base is named, no
preview-language advisories or language runs exist, and uncommitted
working-tree edits are not the unanalyzed subject, they add:

```text
Note: `<base>...HEAD` has no analyzable changed files, so there was nothing to analyze. Deleted files, submodule pointer changes and files ripr does not analyze are not counted, so this empty result does NOT mean no behavior changed.
```

A working-tree read (`--worktree`) names `the working tree has no analyzable
changed files against `<base>`` instead of the range.

For qualifying empty Git ranges, human-full retains the range explanation.
Working-tree reads and committed comparisons that can include skipped files
retain the caveat. When the caveat applies, bounded human output prints it
on its own if `no_scope_provided` is true and a base exists, because the
triage line already names the comparison (#9922). Explicit `--base` and `--worktree` provide scope
and keep the full note for those qualifying empty ranges. GitHub and JSON
retain their existing `no_scope_provided`-gated disclosures; explicit-base
empty ranges do not add the GitHub no-scope annotation or JSON
`scope_disclosures` (#9033, #9222). The #13658
`::warning title=ripr nothing analyzed::` warning is a different signal: it is
gated on the producer-declared `NoScope` outcome (an empty or unparseable
`--diff` from which nothing was parsed), NOT on `no_scope_provided`, and it
does not add the GitHub no-scope annotation, JSON `scope_disclosures` or the
`missing_scope` triage state; explicit-base empty-range behavior (#9033, #9222)
is unchanged. `no_scope` with zero changed files also
covers ranges that only delete files, change submodule pointers or touch ripr
artifacts, so deletion-only, submodule and excluded-artifact ranges still carry
no assurance that no behavior changed.

### Symlink type changes (#13659)

A tracked file that becomes, or stops being, a symlink (git mode `120000`) is
not source and is never analyzed. The diff parser counts each symlink file
section once, and `check` prints on stderr
`ripr: skipped N symlink change(s); ...` stating that the empty result does not
mean the behavior is covered. The stdout surfaces keep their existing
empty-scope wording; the stderr line is the type-change disclosure.

A submodule with uncommitted changes counts as a submodule pointer change too.
Git renders it as an adjacent `-Subproject commit <sha>` and
`+Subproject commit <sha>-dirty` pair with no `160000` mode or `index` header,
so the parser recognizes that pair when no header called the section a regular
file. Such a diff gets the skipped-submodule notice and never the "non-source
file" explanation, and a document that quotes a commit line is not mistaken for
a gitlink (#10648).

### Deleted files and sources git printed as binary (#15324)

A deleted file has no new-side code and seeds no probe. When the result has
no findings, `check` names the deleted files on stderr whatever else changed:
`ripr: diff deleted N file(s) (<paths>); ...`. With no other analyzable
change the line keeps its deletion-only wording; beside another changed file
it says the result covers only the other changed files.

The stdout result names the deletion too (#18054). Beside other changed
files, the human `No findings` line and the `github` all-clear notice say they
cover only the remaining changed files and name the deleted count and first
path, and the human base hint (choose an earlier base) is withheld, since the
range does carry a change. For a deletion-only range, the `github` (and
`missed-txt`) nothing-analyzed warning names the deletion and asks for a
review of the removed behavior instead of telling the reader to check the
diff format.

Only in-scope deleted source is named this way (#21609): a file an adapter
reads, or source in a language ripr does not analyze. Any other deleted file (a
README, a lockfile) joins the non-source count on stderr, like a modified one,
and the human next action says the diff deleted non-source files rather than
that nothing changed. A deletion outside `--path`/`--exclude` belongs to the
scope note or the `scope_filter_matched_nothing` refusal (RIPR-SPEC-0309).

Git prints `Binary files a/<path> and b/<path> differ` instead of hunks for a
file it treats as binary, which for a source file means a `-diff` or `binary`
attribute, or a NUL byte in the file. A patch ripr loads from Git reads
through the attribute (RIPR-SPEC-0001, #14230), so there the section remains
only for a file whose changed lines hold a NUL byte; a `--diff` file can
carry either cause. A section like that for a path in a language ripr routes
carries a `language_scope_unsupported` limitation at the `diff_parse` stage
that names the files, the causes and the recovery (save the file as UTF-8
text, or make the `--diff` patch with `git diff --text`), so the outcome is
never complete over the unread change. The diff parser records each binary
section's path from its own header or rename/copy metadata, with the same
quoting and side-prefix rules as any other section, and drops paths outside
the requested `--path` or `--exclude` scope. ripr's own artifacts and a copy
destination read whole as added source (#15121) are not named. Binary assets
and deleted files keep their existing handling. A `--no-prefix` binary section
(`diff --git src/x.rs src/x.rs` with `Binary files src/x.rs and src/x.rs
differ`) is read by its whole path only when the header and the sentinel
repeat the same token, so a prefixed, mnemonic or renamed section is never
respelled (#15665). Paths in both lines are written terminal-safe.

A source file stored in Git LFS reaches the diff as its pointer: changed
`version https://git-lfs.github.com/spec/v1` or `oid sha256:<64 hex>` lines,
never code. A changed file in a language ripr routes whose changed lines are
all pointer lines (`version`, `oid`, `size`, `ext-<n>-<name>`), with at least
one `version` or `oid` line, is set aside before any adapter reads it, seeds
no probe, and carries a `language_scope_unsupported` limitation at the
`diff_parse` stage naming the files, the cause and the recovery, so the
outcome is never complete over the unread change (#17383). A source file that
quotes a pointer line (a raw-string fixture, a docstring) also changes other
lines, so it stays analyzed. LFS files in no routed language keep their
existing handling.

A well-formed diff whose only sections are file-mode changes changes no
byte. It is a complete empty scope that exits 0, with the stderr note that
the diff changes only binary files or file modes, so the `ripr` pre-commit
hook does not refuse a `chmod +x` commit (#17359). A changed asset that no
language adapter routes (`logo.png`, a font, a `.bin`) is the same complete
empty scope with the same stderr note, alone or beside mode changes (#17362),
so an asset-only commit matches the same asset beside a README edit. A
well-formed diff whose only sections are binary or file-mode changes, with at
least one binary section of a routed source path (or a header that does not
name one unrouted path on both sides; no `@@` hunk), keeps the
`malformed_diff` limitation token in JSON
for schema stability, with the detail `The diff is well formed but contains only binary
or file-mode changes, so no text hunk was analyzed.` Its plain-word label in
the human `check` limitation line, the editor incomplete-scope sentence and
the task-first summary is `the diff has only binary or file-mode changes`,
never `the diff could not be parsed`; input with no parseable section keeps
the parse label. The stderr zero-findings hedge and the label share one
classification, `AnalysisLimitation::is_non_text_only` (#15862). The
`--diff` zero-findings hedge ("if the diff file is not a valid unified diff")
also stays silent for any complete empty-scope outcome, such as a
deletion-only or mode-only patch: the pipeline has already named why nothing
was analyzed, and garbage input carries `malformed_diff` instead. An empty
`--diff` input gets its own stderr line saying the diff is empty (#17359). When
ripr loaded the diff from a Git range itself (`ripr diff`, `ripr pr-evidence`),
that line says the `<base>...<head>` range has no changes and never names
`--diff`. `ripr diff` scopes its diff to the analyzed root, so its line claims
only that root and, after a typed `--root`, says to pass `--root` naming the
directory if the changes are outside it. `ripr pr-evidence` does not scope its
diff to `--root`, so its line gives neither. With `--head HEAD` the line says
uncommitted edits are not read and points at `ripr check` (keeping a typed
`--root`) or an earlier `--base`; with another `--head` it asks for an earlier
`--base` or a different `--head`. It names no example revision and never says
that committing is enough (#20513). A section
counts as a mode change only with six-digit octal `old mode`/`new mode`
values, and as a binary change only with a `Binary files ... differ`
sentinel or a complete `git diff --binary` patch: the `GIT binary patch`
marker, then one or more blocks of a `literal <n>` or `delta <n>` line, data
lines in Git's base85 form (a length character and the matching count of
base85 characters, checked structurally and not decoded) and a closing blank
line. Once the marker appears the patch must complete, even beside a valid
mode pair, and any other line inside it makes the section malformed. A
lookalike such as `old mode invalid`, a bare marker, a size line followed by
other text, or a valid forward block with a corrupt reverse block keeps the
parse label.

### Non-claims

- This spec does NOT change the exit code or gate authority.
- An empty result with no-scope disclosure does NOT mean the diff is safe; it
  means nothing was analyzed.
- This spec does NOT change what the analyzer classifies.
- This spec does NOT auto-run the suggested scope for the user.

## Non-Goals

- Disclosure in SARIF, GitHub, badge, or repo-exposure output formats.
- Auto-detecting which base revision to suggest.
- Changing JSON, exit codes, triage state or classification when scope is explicitly provided and the result is empty; only the human note above is added.
- Runtime mutation testing, coverage measurement, or correctness claims.

## Required Evidence

- CLI arg parse result for `--diff` and `--base` flags (scope providers).
  `--mode` is a speed tier and is explicitly NOT a scope provider.
- `CheckOutput.no_scope_provided: bool` field (additive, default `false`).

## Inputs

| Input | Required? | Purpose |
| --- | --- | --- |
| CLI argv `--diff`, `--base` presence | yes | Determines `scope_explicitly_provided` signal; `--mode` is NOT a scope provider |
| Analysis result `findings.is_empty()` | yes | Disclosure only fires for empty results |

## Outputs

| Output | Schema impact | Notes |
| --- | --- | --- |
| Human text `Note:` line | None | Additive; absent when scope was provided, except the narrower explicit-base empty-range note (#9033); does not change exit code |
| JSON `scope_disclosures[]` | Additive field | Absent when scope was provided (including an explicit base with an empty range), except a deletion-only Git range, which gets one `deleted_files_not_analyzed` entry (#17931); no schema version bump |

## Acceptance Examples

1. **No-scope case (the bug)**: bare `ripr check` with no args → human output
   includes `Note: no analysis scope was provided` and guidance; JSON includes
   `scope_disclosures[0].scope_status == "no_scope_provided"`.
2. **Scope provided, empty**: `ripr check --base origin/main` produces 0 probes
   → existing "No diff-derived mutation exposure probes found." message, plus
   (#9033) the narrower human-only note that `origin/main...HEAD` has no
   analyzable changed files, with the skipped-file caveat only when Git's
   revisions leave room for omitted changes;
   NO `Note: no analysis scope was provided` guidance; NO `scope_disclosures`
   in JSON unless the range only deletes files (#17931).
3. **Scope provided via diff**: `ripr check --diff comment.diff` produces 0
   probes → no disclosure and no range note: the supplied diff, not a Git
   range, was analyzed, even when `--base` is also given
   (`--diff empty.patch --base HEAD`).
4. **Speed tier without scope, empty range**: `ripr check --mode fast`
   (no `--diff`/`--base`) on an established-but-empty default range →
   disclosure fires but names the compared base (`<base>...HEAD` has no
   analyzable changed files); it does NOT claim no scope was provided (#4012). `--mode`
   is a speed tier, not a scope provider.
5. **Full-repo scan via format**: `ripr check --root . --format repo-exposure-md`
   → no guidance. `--format repo-exposure-md` triggers a repo-scope analysis;
   scope is real (not empty), NOT `--mode fast`. The format stays valid when
   requested explicitly; no-scope guidance recommends `ripr pilot --root .`.
6. **Bare run that analyzed changes (#4012)**: bare `ripr check` that resolved
   a default base and analyzed changed files with 0 probes → ordinary
   analyzed-empty result: NO `Note:` guidance, NO `missing_scope` triage
   state, NO `scope_disclosures` in JSON.

## Test Mapping

- `crates/ripr/src/output/human/tests.rs::render_emits_no_scope_guidance_when_no_scope_provided_and_empty`
- `crates/ripr/src/output/human/tests.rs::render_omits_no_scope_guidance_when_scope_provided_and_empty`
- `crates/ripr/src/output/human/tests.rs::render_no_scope_guidance_uses_conservative_static_language`
- `crates/ripr/src/output/human/tests.rs::guidance_recommends_pilot_not_mode_fast`
- `crates/ripr/src/output/json/tests.rs::json_render_emits_scope_disclosures_when_no_scope_provided`
- `crates/ripr/src/output/json/tests.rs::json_render_omits_scope_disclosures_when_scope_provided`
- `crates/ripr/src/output/json/tests.rs::json_guidance_recommends_pilot_not_mode_fast`
- `crates/ripr/tests/cli_smoke.rs::check_mode_fast_alone_on_empty_range_names_compared_base_smoke` (#4012: empty established range names the base, never claims no scope)
- `crates/ripr/tests/cli_smoke.rs::check_bare_run_on_changed_files_shows_no_scope_disclosure_smoke` (#4012: bare run that analyzed changed files emits no disclosure in any form)
- `crates/ripr/tests/cli_smoke.rs::check_default_base_with_clean_worktree_names_the_empty_range` (#4012, #17440: the clean range names its base and omits working-tree and skipped-file warnings)
- `crates/ripr/tests/cli_smoke.rs::check_with_base_scope_does_not_show_no_scope_disclosure_smoke` (explicit `--base HEAD`: no "no analysis scope was provided" disclosure, and the empty range is named as having no analyzable changed files)
- `crates/ripr/tests/cli_smoke.rs::check_diff_file_with_base_does_not_report_a_git_range_note` (#9033: `--diff empty.patch --base HEAD` in both human formats)
- `crates/ripr/tests/cli_smoke.rs::check_explicit_base_deletion_only_range_does_not_claim_no_behavior_changed` (#9033: a deletion-only range never gets a "no behavior changed" assurance)
- `crates/ripr/tests/cli_smoke.rs::check_default_base_deletion_only_range_does_not_claim_no_behavior_changed_in_any_renderer` (#9222: a default-base deletion-only range never gets a "no behavior changed" assurance in human, GitHub or JSON output, and still says nothing was analyzed)
- `crates/ripr/src/output/human/tests.rs::explicit_base_with_an_empty_range_explains_the_empty_result` (#9033: range and working-tree wording, bounded and full forms)
- `crates/ripr/src/output/analyzed_revisions/tests.rs::head_is_contained_only_when_the_merge_base_is_head_and_the_base_is_ahead` (#14265: the contained-HEAD predicate and its refusals, including an unresolved base tip)
- `crates/ripr/src/output/human/tests.rs::a_base_that_already_contains_head_names_that_cause_in_the_headline` (#14265: the contained-HEAD headline in both human forms, beside the same-commit, working-tree and changed-files controls)
- `crates/ripr/tests/cli_smoke/diff_nothing_analyzed.rs::a_deleted_file_beside_another_change_is_named` (#15324: a deleted file beside another changed file is named on stderr; a diff with no deletion prints no deletion line)
- `crates/ripr/tests/cli_smoke/diff_nothing_analyzed.rs::a_source_file_rendered_as_binary_makes_the_outcome_incomplete` (#15324: a binary-rendered `.rs` section, including a C-quoted name, makes the outcome incomplete with a typed limitation; a binary asset, a text-only diff, a binary source outside the `--path` scope or matched by an exact `--exclude` of its decoded name, and one under `target/ripr` stay complete)
- `crates/ripr/tests/cli_smoke/diff_nothing_analyzed.rs::a_binary_rendered_copy_read_as_added_source_is_not_named_unread` (#15324: a copy destination read whole as added source is not named)
- `crates/ripr/tests/cli_smoke/diff_nothing_analyzed.rs::a_mode_only_diff_is_not_labelled_unparseable` (#15862: real git mode-only and `--binary` patches keep the `malformed_diff` token and well-formed detail in JSON and read the binary/file-mode label in human output and stderr; an invalid-mode lookalike, a bare `GIT binary patch` marker, a size line followed by non-base85 text, a corrupt reverse block, an unfinished patch after a valid mode pair and garbage input keep the parse label)
- `crates/ripr/tests/cli_smoke/diff_nothing_analyzed.rs::an_empty_git_range_names_the_range_not_a_diff_path` (#20513: `diff` and `pr-evidence` name the empty range; `check --diff` on an empty file still names `--diff`)
- `crates/ripr/tests/cli_smoke/diff_nothing_analyzed.rs::an_empty_range_under_a_subdirectory_root_claims_only_what_it_read` (#20513: a change outside `--root` leaves the `diff` range empty, reported as empty under the analyzed root only; `pr-evidence` reads that change, and on an empty range claims no root scope and gives no `--root` advice; the typed root is carried, quoted, into the suggested command)
- `crates/ripr/tests/cli_smoke/diff_nothing_analyzed.rs::an_empty_range_keeps_a_typed_dot_root_from_a_workspace_member` (#20513: `diff` and `pr-evidence` run from a workspace member keep a typed `--root .` in the suggested `ripr check`)
- `crates/ripr/tests/cli_smoke/diff_nothing_analyzed.rs::the_empty_range_next_step_can_change_the_result` (#20513: no commit-and-rerun advice; following the named `--base` leaves the empty range, also for another `--head`)
- `crates/ripr/src/analysis/pipeline/tests.rs::git_range_input_is_restored_when_the_run_unwinds` (#20513)
- `crates/ripr/tests/cli_smoke/diff_nothing_analyzed.rs::a_mode_only_diff_is_a_complete_empty_scope` (#17359, #17362: a mode-only diff and a `logo.png` sentinel or `--binary` patch are complete `no_scope` with exit 0; the same patch on `src/blob.rs` keeps exit 2) and `crates/ripr/src/analysis/pipeline/tests.rs::non_text_shape_separates_binary_bytes_from_mode_only` (routed binary, unrouted assets, and fail-closed rename and ambiguous-header sections)
- `crates/ripr/src/analysis/diff/path/tests.rs::prefixless_binary_sections_read_only_on_exact_agreement` (#15665: root-level, nested and quoted prefixless sections are read; prefixed, renamed, deleted and traversal sections are not)
- `crates/ripr/src/analysis/diff/parse/tests.rs::binary_sections_record_their_own_decoded_path` (#15324: modified, added, quoted, renamed and mnemonic binary sections record their decoded path; deleted and text sections do not)
- `crates/ripr/src/analysis/diff_intake_disclosure/tests.rs::only_unread_routed_sources_are_named` (#15324: routed source paths are named, assets and paths already read are not)
- `crates/ripr/tests/cli_smoke.rs::check_on_a_branch_its_base_already_contains_names_that_cause` (#14265: built binary on a branch behind `main`, both `HEAD~1` arms, explicit `--base`, and a feature-branch control)
- `crates/ripr/src/output/human/tests.rs::empty_range_note_is_suppressed_when_it_would_be_untrue_or_redundant` (#9033: off for other outcome kinds, changed file count alone, no base, unanalyzed working tree, preview advisories and language runs)
- `crates/ripr/src/output/github/tests.rs::render_no_scope_outcome_is_a_warning_not_a_clean_notice` (#13658: a producer-declared `NoScope` outcome emits the `ripr nothing analyzed` warning, never the all-clear notice)
- `crates/ripr/src/output/human/agent_tests.rs::agent_no_scope_outcome_is_not_done_but_complete_no_findings_is` (#13658: agent format refuses `done` on a `NoScope` outcome; a complete no-findings run still says `done`)
- `crates/ripr/tests/cli_smoke.rs::check_empty_diff_file_is_not_a_clean_result_in_agent_and_github` (#13658: end-to-end — an empty `--diff` file in agent and GitHub formats carries the stop/warning, never the clean-result claim)

- `crates/ripr/tests/cli_smoke.rs::check_machine_formats_on_clean_base_branch_name_the_last_commit_rerun` (#14423: agent `stop=` and JSON `scope_route` name the last-commit rerun, the rerun analyzes it, also for an `origin/main` default base; root commit, detached HEAD, feature branch, ignored and untracked source keep no route)
- `crates/ripr/tests/cli_smoke.rs::check_clean_base_branch_with_parent_analyzes_last_commit_in_human_only` (#13644: human-only last-commit fallback, stderr label, drill-ins on `HEAD~1`, JSON unchanged, explicit `--base` not rescoped, clone with `origin/main`, ignored source keeps the empty result)
- `crates/ripr/tests/cli_smoke/leftover_check_honesty.rs::discarded_last_commit_retry_prints_no_deletion_note` (#15330: a discarded deletion-only retry prints no "diff deleted" note; explicit `--base HEAD~1` keeps it)
- `crates/ripr/tests/cli_smoke/leftover_check_honesty.rs::adopted_last_commit_retry_prints_its_buffered_disclosures` (#15330: an adopted retry prints its buffered rename note before the last-commit label)
- `crates/ripr/tests/cli_smoke/leftover_check_honesty.rs::a_last_commit_without_source_names_an_earlier_one_to_check` (#20297: the pointer skips a tests-only commit and its command shows the change; a last commit with source, JSON and a new branch print none; a new branch without a commit is told to edit and re-run)
- `crates/ripr/src/output/human/agent_tests/outside_root_tests.rs::a_partly_analyzed_diff_names_the_files_left_out_before_the_terminal` (#19556: `scope=partial` with the count, names and rerun precedes `done=`; `verify=` stays last and unchanged), `::an_unchanged_root_names_the_outside_files_as_the_only_changes` (`scope=outside_root_only`, three names then `+N`), `::separators_in_a_file_name_stay_inside_the_scope_record`, `::a_checkout_path_with_a_newline_or_pipe_keeps_the_rerun_on_the_record` (one record per run; the decoded rerun equals the command), and `::a_run_with_no_outside_changes_has_no_scope_line`; end to end, `crates/ripr/tests/nested_root_outside_changes.rs::agent_stdout_names_the_outside_files_with_a_scope_record` (built binary: `outside_root_only`, then `partial`, and no record from the top level)

## Implementation Mapping

- `crates/ripr/src/app.rs` — `CheckOutput::no_scope_provided` field (additive, default `false`).
- `crates/ripr/src/app/check/output_builder.rs` — sets `no_scope_provided: false` (library API always has scope).
- `crates/ripr/src/cli/commands/check.rs` tracks `scope_explicitly_provided`.
  It sets `output.no_scope_provided` only for diff-scoped output without
  explicit scope, findings or analyzed changed files.
- `crates/ripr/src/output/human.rs` — emits `Note:` guidance in the empty-findings branch when `no_scope_provided`.
- `crates/ripr/src/output/github.rs` — emits the `ripr no analysis scope` annotation with the same range wording; also emits the `ripr nothing analyzed` warning for a producer-declared `NoScope` outcome (#13658).
- `crates/ripr/src/output/human/agent.rs` — refuses `done` and prints the `stop=nothing was in scope` line for a producer-declared `NoScope` outcome (#13658).
- `crates/ripr/src/output/json/report.rs` — emits additive `scope_disclosures[]` when `no_scope_provided`.
- `crates/ripr/src/analysis/diff_intake_disclosure.rs` — the deleted-file stderr line and the binary-rendered source selection, detail and recovery (#15324); `crates/ripr/src/analysis/diff/parse.rs` records each deleted and binary section's path.

## CI Proof

- `RUSTFLAGS="-D warnings" cargo build -p ripr -p xtask` — exit 0 each.
- `cargo test -p ripr -p xtask` — all pass including the disclosure tests.
- `cargo clippy -p ripr -p xtask --all-targets -- -D warnings` clean.
- `cargo fmt --check` clean.
- `cargo xtask check-static-language` pass.
- `cargo xtask check-architecture` pass.
- `cargo xtask check-no-panic-family` pass.
- `cargo xtask check-doc-artifacts` pass.
- `cargo xtask check-doc-index` pass.
- `cargo xtask check-spec-format` pass.
- `cargo xtask check-traceability` pass.
- `cargo xtask check-output-contracts` pass.
- `cargo xtask check-support-tiers` pass.
- Behavioral repro: (a) `ripr check` (no args) on an empty range prints the
  base-naming `Note:` in human output and `scope_disclosures` in JSON; with no
  established base it prints the legacy `Note: no analysis scope was provided`;
  (b) `ripr check --mode fast` (no diff/base) on an empty range likewise names
  the compared base — `--mode` is a speed tier, not a scope provider; (c)
  `ripr check --diff <file>` with 0 probes shows NO guidance; (d) `ripr check
  --root . --format repo-exposure-md` does a real repo scan (Scope: repo) and
  shows NO guidance; (e) bare `ripr check` that analyzed changed files with 0
  probes shows NO guidance in any form (#4012).

- (f) bare `ripr check --format human` (the default; `human-full` excluded)
  on a clean checkout of the resolved base branch analyzes the last commit
  (`--base HEAD~1`) and labels that on stderr (#13644). It applies only when
  HEAD is that branch at the same commit (or `origin/<branch>` is the base and
  `<branch>` is `main`/`master` or no other base candidate exists, so a
  feature-branch clone keeps the #7644 base hedge),
  `HEAD~1` exists, no tracked source edit or untracked source file is
  pending (tracked, untracked or ignored), and no scope, output directory or artifact was requested. Drill-in
  commands then name `--base 'HEAD~1'`, and every `rerun with` format hint
  reads `--base HEAD~1 --format ...`, because no other format rescopes
  (#20454). Rationale (#13644): agents otherwise
  spend a dead-end call on "nothing in scope" before `--base HEAD~1`. Machine
  formats (JSON, SARIF, GitHub) keep the empty-range contract so CI runs on
  `main` are unchanged. When the retry fails or finds no changed file, the
  original empty result and its `--base HEAD~1` next action are kept. The
  retry spends only the remaining `--timeout` (skipped below one second) and
  is labeled on stderr only after its result replaces the output, never
  through the progress stream; its git probes honor `--git-timeout`.
  The retry's post-analysis diff disclosures (deletion-only, rename,
  submodule, symlink, unanalyzed, artifact, zero-file and truncated-stream
  notes) are buffered and print, before that label, only when its result
  replaces the output; a discarded retry prints none of them (#15330). Other
  stderr lines (the committed-history missing-path note and `--verbose`
  diagnostics) still print as the retry runs.
  When the retry checked no changed behavior (docs, a version bump, tests
  only), one more stderr line after the report names the newest earlier
  first-parent commit, among the last 50, that changed a source file of an
  enabled language outside tests, benches and examples, with the
  `ripr check --root <root> --base HEAD~N` command that checks from it (#20297).
  It is a pointer only: the analyzed range, the report and the exit code stay
  as they are, and nothing is printed when there is no such commit or Git
  cannot say.

## Metrics

- Gate: all disclosure acceptance tests pass.
- Promote to accepted when a new-user onboarding scenario confirms the empty-
  no-scope result is no longer read as "clean."
