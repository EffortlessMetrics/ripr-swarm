# RIPR-SPEC-0147: Typed analysis-outcome projection

Status: proposed

Issue: #2829

Related work: #2827, #2828

## Problem

Every diff-scoped analysis result must preserve the producer's typed
completeness and limitation facts. Empty findings and zero probes are not
enough to establish that the input was fully analyzable.

## Behavior

The generated agent instructions ask for one bounded Agent-format check, read as
a list of places to look, and never for a second one (#21275).
The report's final `verify=` line (#13516) projects the complete outcome, analysis
completeness, full summary counts and worktree/partial/no-scope disclosures,
including untracked source excluded from the diff in a language enabled for
the run (`untracked_source_excluded`), from one app-owned verdict
(`CheckOutput::verification`). An agent's new file stays untracked until
`git add -N`, so an untracked enabled-language path is exactly the edit a
working-tree diff would silently miss; the enabled set is the one the
producer recorded for the run, and an unknown set refuses on any untracked
routed path. An untracked file in a disabled language would not be analyzed
even if staged, so it does not refuse. Gitignored source does not refuse: the
repository excludes it deliberately (dependency trees, virtualenvs, build
output, nested worktrees), it is almost never the agent's edit, and refusing
on it would make `verify=complete` unreachable in ordinary repositories; the
human, GitHub and JSON disclosures keep naming it;
full JSON is an explicit drilldown. The report must describe the same root,
base and saved source; changed inputs require a fresh check. The consumer
requires `verify=complete` (or `verify=complete_with_limits`, below) before claiming done. An empty findings list alone is not completion evidence.
When full summary findings exceed full summary exposed findings the refusal
reason is `unexposed_findings_remain` (#13825). It names what it counts rather
than "gaps": a limited finding (`static_unknown`, `propagation_unknown`, ...)
is reported under the header's `limits=`, not `gaps=`, so the record never
claims gaps remain beside a `gaps=0` header.
When that is the only unmet condition and every unexposed finding is an
analyzer limit no test edit can close (a candidate-current, non-preview,
non-withheld `static_unknown`, `infection_unknown` or `propagation_unknown`
finding that a reaching related test pins `strong`/`medium` here or, as an
examined-only row (selected by role, not `miss`), on another finding
of the same owner function in the run, with no owner-bound related
test asserting only weakly), the record
reads `verify=complete_with_limits|...|limits=CLASS:COUNT,...` (#14821), and
the consumer may finish with those limits disclosed. It upgrades no finding
and establishes no test adequacy; `no_static_path`, `weakly_exposed` and
`reachable_unrevealed` findings, weak related tests and suppressed unexposed
findings keep the refusal.
A test that pinned the function before the change says nothing about the
changed line, so when the run carries its changed-line index the vouching test
of a candidate-current finding must be one the analyzed diff adds: the line
the test starts on is an added line (#20302). Until an added test reaches the
function, a limit with no named static cause is listed as an
`unconfirmed_gaps=` row under a non-terminal `open=` line asking for one exact
test of the changed line, and the record stays `verify=refused`; the loop then
has one bounded round of work instead of ending with no test written. Rows
packed past the bounded related-test list no longer refuse a finding that an
added exact test vouches for. A line another finding reads `exposed` on keeps
the diff-blind rule, as does a run without the index. No class, stage or count
changes, and an older test edited in place does not count as added.
Explain navigation retains its printed format for artifact replay with an
explicit suppression policy, since that combination refuses Agent format.

The diff pipeline consumes `AnalysisLimitation` records from the parser and
language adapters without reconstructing them from warning text. It publishes
one `AnalysisOutcome` containing:

- a closed outcome kind (`complete_*`, `partial_with_limitations`,
  `unsupported_input`, `no_*`, or `analysis_failed`);
- changed, candidate, probe, and finding counts;
- typed limitations with producer stage, affected items, and recovery route;
- a portable input identity and the static-analysis claim boundary.

Malformed non-empty diff input is a typed `malformed_diff` limitation at the
diff-parse stage and produces `unsupported_input`; it is never represented as
complete zero scope. Disabled preview-language files and configured generated
source skips are typed limitations as well, while a producer-declared partial
fact packet remains advisory rather than complete. An EOL-only whole-file
rewrite is a churn-shape typed limitation (`eol_only_churn`, diff-parse
stage) that may ride on a complete outcome — the changed scope was fully
analyzed, so it never makes the analysis incomplete — and a line-one BOM-only
rewrite is excluded from that pairing so it is not disclosed as churn (#4952,
#4959). A truncated producer stream
(#4375) is the same malformed-input contract: a file section that parses a
textual header but closes without a validated hunk body is typed
`malformed_diff` at the diff-parse stage and produces `unsupported_input`,
never a complete zero-changes result. The evidence is per-section, so a
complete hunk in one file does not mask a later truncated section and a valid
hunkless gitlink or binary section does not suppress truncation detection
elsewhere in the same diff; a truncation observed beside an adapter
limitation is independent evidence and survives into the typed outcome.

A standalone edited binary rename admitted by the non-text limitation guard
remains `unsupported_input`, even though rename metadata registered a changed
path without text hunks. The existing deletion, submodule, artifact and
prior-limitation guard conditions are unchanged. Pure rename-only input without
content changes retains complete `no_changed_lines`. A diff whose only sections
are file-mode changes changes no byte, so it is a complete empty scope
(`no_scope`, exit 0), not `unsupported_input` (#17359). A binary section of an
asset no language adapter routes (`logo.png`, a font) is the same: its bytes
are no more unread than a `.md` file's lines, so a diff of only such sections
and mode changes is a complete empty scope too (#17362). A binary section of a
routed source path, or one whose header does not name a single path on both
sides (a rename between two names, an ambiguous or non-`a/`/`b/` prefixed
header), or one whose `rename`/`copy` line names a routed path, keeps the
refusal anywhere in the diff.

A `copy from`/`copy to` section is not a rename: its source stays in place,
so every line of the destination is new code the patch does not carry. When
the section's header and both lines name the same pair of paths, the diff
intake reads the destination from the working tree as an added file, the
changed lines the patch names without copy detection. A destination that is
not a regular file below the root is disclosed as
`changed_file_absent_from_worktree`.

For ordinary two-way hunks, malformed input includes invalid numeric ranges
and a body that disagrees with the declared old/new line counts at EOF or a
hunk/file boundary. Omitted counts mean one and explicit zero counts mean zero;
the no-newline marker does not consume a source line. Coordinates and counts
must use unsigned ASCII digits. Ranges with positive counts must start on a
one-based line and may not reach an unusable `usize::MAX` coordinate.
Zero-count sides may start at zero.
If an excess body exhausts a coordinate counter, the counter backstop closes
the hunk before emitting that unusable added/removed coordinate.
An excess body line on a zero-count side must not emit primary line zero.
Malformed diff input remains incomplete independently of enabled language
adapters; language-scoped conflict and n-way exclusions remain unchanged.
Previously parsed changes remain advisory evidence, carrying `malformed_diff`,
`diff_parse`, and `retry` through the existing outcome projection. Existing
metadata-only section handling is unchanged by span accounting.
This detects declared-span mismatch, not an entirely missing later
section after a complete hunk, and does not authenticate the input producer.
Paired plain `---`/`+++` markers are ordinary body lines while both declared
sides can consume them: a removal/addition of source text beginning `--`/`++`
is indistinguishable from that pair. Truncation before such an ambiguous plain
section cannot always be identified; unambiguous boundaries remain checked.
Text after a hunk whose declared counts are complete is not that hunk's body
(#14072): empty lines there are padding, and git's mail signature separator
(`-- `) or mbox message separator (`From <object id> <date>`) ends the hunk, so
a patch saved with trailing blank lines and `git format-patch` output are
well-formed input. Any `+`, `-` or space-prefixed line past the declared counts
is still an excess body line, also behind such padding, and a hunk that still
owes lines reads an empty line as context and `-- ` as a removal.

A path whose hunks arrive from file sections on both sides of a commit
boundary (an mbox `From <object id>` line from `git format-patch --stdout`, or
a `commit <object id>` header from `git log -p`), or whose later section's
`index` line starts from a different old blob than its first (headerless
`git log -p --oneline` or custom formats), has no single coordinate space: a series that edits the file in two commits, or a later commit that
renames, copies or deletes an edited path, describes a different version of the
file in each section. None
of that path's lines are read, and a located `language_scope_unsupported`
limitation at stage `diff_parse` names it with recovery `use_two_way_diff`
(analyze one diff of the whole change). It is kept only for a path in an
enabled analyzed language and outside ripr's own artifact roots; paths changed
in a single section of the same input keep their lines, and an operator scope
that admits only refused paths reports the limitation rather than
`scope_filter_matched_nothing` (#15268). The refusal makes the outcome
`partial_with_limitations`, never complete, with the exit status of other
partial outcomes rather than the `unsupported_input` exit. Sections of one
two-way diff that repeat a path with no commit boundary and no differing old
blob (a hand-assembled diff with one section per hunk, or a file/symlink type
change written as a deletion plus a creation) share one old/new pair and are
read together as before. A refused path in a
language that is routable but not enabled is dropped like any other
out-of-language limitation, so it carries no refusal and no preview advisory.

A `diff --git` section whose header names one path under two different
mnemonic side prefixes (`i/`, `w/`, `c/`, `o/`, as git writes under
`diff.mnemonicPrefix`) is read as the same section with `a/` and `b/`.
A header repeating one token on both sides, a header whose two paths differ,
and a section carrying rename or copy metadata keep their literal paths; other
custom side prefixes are not guessed (#15103). When such a path reads as
absent but the same path without its first component is a regular source file
under the analysis root, the absent-file limitation stays and its recovery adds,
as a conditional hint beside the checkout recovery, that a custom side prefix
would explain it and names `git diff --src-prefix=a/ --dst-prefix=b/` or
`--no-prefix`.

Limitation paths retain filename whitespace, including leading and trailing
whitespace. Portable slash and current-directory normalization must not collapse
distinct filesystem names. The same path identity survives construction,
sorting/deduplication, serialization and deserialization, so recovery names the
actual unavailable file and preview counts exclude only that file (#5110).

TypeScript parse failures on legal Unix drive-like source names retain their
syntax limitation and static-unknown finding (#8424). If the portable DTO cannot
represent the source path, omit that path field and name the source in bounded
detail, matching the Rust/Python parse-failure fallback. This does not disable
the adapter, change its syntax-limit taxonomy, or promote its evidence.
The fallback detail keeps a SHA-256 identity of the native source-path bytes and
the parser cause before the bounded source sample. A long path cannot consume
the entire cause or make distinct file failures deduplicate solely because their
displayed samples share a prefix.
Reserve space for the source sample before bounding a long parser cause, and
bound that cause before DTO detail validation. Character budgets apply to both
ASCII and Unicode diagnostics; a long cause must not erase source identification.

Human output must name incomplete or unsupported analysis before any empty
finding message and must state that zero findings is not a clean result when a
limitation exists. JSON/status output must expose the same DTO and derive
`analysis_complete` from its closed kind; it must not maintain an independent
completeness flag.

Compact `check --format agent` projects an incomplete producer kind as
`analysis=incomplete|outcome=<kind>` before its findings or terminal message.
It previews one producer limitation with its recovery intact and names any
remaining limitations for inspection through JSON. Partial, unsupported and
failed outcomes never emit `done=`, including when retained findings are all
exposed. With no test-side action left, `stop=` states that the analysis is
incomplete rather than claiming a clean result. Retained test-side gaps keep
their detail and navigation as advisory evidence beneath the incomplete state;
they do not acquire a contradictory completion or stop claim. Complete outcomes
retain their existing triage behavior (#13138). When the incomplete `stop=`
leaves no other route, `next=` names the `ripr explain` drill-in for the same
triage-selected finding that the human `Next:` and the JSON
`canonical_next_action.stop.detail_route` name, so the agent format is not the
one surface without a route on a partial run.

A run that analyzed nothing because the diff held no analyzable source (for
example docs-only; the empty-diff `no_scope` case is RIPR-SPEC-0083) never emits `done=` in the agent format and never prints the
clean GitHub notice; it states the not-established state instead (#13658).

The diff-scoped `check` and `diff` CLI commands map the producer's
`unsupported_input` kind to exit `2` after writing the original report
(#7440 for check, #7793 for diff). Retained findings, counts,
input identity and limitation recovery remain intact; a second refusal document
must not be appended. Complete kinds, including explicit empty-input `no_scope`,
and `partial_with_limitations` retain advisory exit `0`. Neither incomplete
analysis generally nor zero findings owns this decision. Repo-only formats do
not consume this diff outcome and keep their own status contract.

### Amendment (#15274 repro 6): a removed line's twin beside an exposed replacement

One base-side finding also counts as a test-unclosable limit: the
`static_unknown` twin of a removed line (`source_currentness =
base_deleted`) whose replacement, at the same owner, file and line, has a
non-withheld, candidate-current, non-preview `exposed` finding in the same
run. No test edit can reach the deleted text. The reach rule and the
exact-pin rule above still apply to it. Its own contributing row, which the
twin's probe cannot grade (`unknown`), may count only through the same-owner
exact voucher. Every other finding's rows keep the ordinary rule. A twin
without an `exposed` replacement at that line, a moved or renamed one, and
any other class keep the refusal.

### Amendment (#18038): a run that checked no behavior says why

When every changed Rust file in scope is test, bench or example code, or a
loose file outside any `src` layout, the Rust adapter attaches one advisory
`evidence_only_change` limitation to the complete `no_behavioral_candidates`
outcome. It names the file count, the count per source role and a bounded file
list, and its recovery (kind `verify_separately`, since nothing failed; #20835)
says to rerun against a base before the production change. Any other changed Rust file in scope (a production file, even
comment-only; an orphan module; an absent file; a non-UTF-8 name; a skipped
generated file) or a bounded partition suppresses it, so an ordinary source-plus-test diff is unchanged. Like
`verification_only_change` it does not make the analysis incomplete.

Every format shows it: the JSON outcome lists it, human output replaces the
`No findings` line with `Nothing to check: every changed Rust file in scope
is test, bench or example code ...`, and the `github` and `missed-txt` streams print their advisory
limitation lines. On a complete run with no findings, `check --format agent`
prints one `note=<kind>|reason=...|recovery=...` line per advisory disclosure
other than `requested_scope_excluded`, and its terminal `done=` says no changed
production behavior was checked and points at the `note=` lines.

### Amendment (#18053, #18055): every language, and inline test code

A production Rust file whose changed lines all sit in inline test code
(`#[test]` functions or inline `#[cfg(test)]` modules, plus the attribute,
opening and closing lines of a module the diff added whole) is evidence for
this disclosure; a removed line counts only when the new lines on both sides of
it sit in one test module or one test function.
The Python and TypeScript/JavaScript adapters attach `evidence_only_change`
when every changed file they counted is a test file by their own rules. The
pipeline keeps these records only when every language with changed files
vouched for its files, no non-advisory limitation is present and no source
file was deleted; otherwise it drops them, so a mixed-language diff with any
unvouched change reads as before. Human output names "every changed source
file in scope is test code" in place of the Rust-only wording.

A changed Rust attribute that can change behavior seeds no probe and is not
judged: the Rust adapter records one `language_scope_unsupported` limitation
per file, with recovery `verify_separately` and detail
`attribute_change_not_judged` naming each attribute and line (as many as fit;
`affected_items` counts all), and the outcome
is incomplete (#21700). No finding or credit is added. Only a closed set is
read as no behavior: `doc`, the lint levels, `must_use`, `deprecated`,
`inline`, `cold`, `non_exhaustive`, `automatically_derived`, the `rustfmt`,
`clippy`, `rustdoc`, `diagnostic` and `rust_analyzer` tool namespaces, the
crate-level `no_std`, `no_main`, `feature` and `recursion_limit`, and a
`cfg_attr` that introduces only these, whatever its condition. Attributes are
compared per holder: the item path, and for a statement, expression, match arm
or items that share a path (`cfg` twins) also the holder's tokens, so a `cfg`
moved between two such holders is recorded, and so is an unchanged attribute
that falls onto another holder when the code around it is inserted or deleted.
A reordered `derive` list, a reformatted attribute, an item moved within its
file or an edit of only what the attribute is on records nothing. Known holes,
which record nothing: a move between token-identical statements; an attributed
holder deleted while a different one carrying the same attribute is added; and,
inside a macro call's tokens, an unchanged attribute that falls onto another
entry. Known extra notices: a body edit on the line of an attributed entry
inside a macro call, and an edit of an attributed statement that an identical
unattributed statement in the same item still matches. An item the diff adds or removes whole, code that is
test code on both sides, `macro_rules!` bodies and verification-only lines
keep their existing handling. Adding or removing the std `Clone` or `Copy`
derive records nothing, unless the file imports either name from outside
`std` and `core`; every other derive, `Debug`, `PartialEq`, `Eq`,
`PartialOrd`, `Ord`, `Hash` and `Default` included, is recorded.

## PR boundary

PR A of #2829 owns parser-to-pipeline, human, JSON, and status projection plus
complete-versus-limited zero-result parity. PR-B1 owns the additive SARIF
run-level disclosure and diff-scoped native/Shields badge downgrade. PR-B2
owns gate and PR-evidence-summary consumption: an
`analysis_complete: false` envelope is never a clean gate input and is
retained, with its outcome kind and recovery limitations, in the summary.
The B2 ownership includes `crates/ripr/src/output/gate/input.rs`,
`crates/ripr/src/output/gate/tests.rs`,
`crates/ripr/src/output/gap_decision_ledger.rs`,
`crates/ripr/src/app/pr_summary/`, and the compatibility forwarding surface
under `xtask/src/reports/pr_evidence_summary/`. PR-C owns LSP consumption: the
committed editor snapshot, analysis status, workspace status, and
top-limitation command retain the typed outcome and derive
`limited_incomplete_input` without treating zero findings as complete.
Generated-CI and agent projections are covered by serial follow-up slices.
This slice owns the generated-CI handoff: `ripr-pr` preserves the producer's
canonical check JSON at `target/ripr/pr/check.json`, removes a stale copy
before each run, and pull-request workflows pass that artifact to
review-comments. The workflow does not infer completeness from the PR-evidence
summary packet. The first agent parity slice is the generated workflow and
`agent review-summary` handoff described below. The receipt parity slice now
consumes the same artifact through a shared validator, copies the typed outcome
and semantic digest, and emits an explicit missing or invalid state instead of
a clean-looking legacy receipt. Agent packets copy the typed producer envelope
when diff-scoped and explicitly mark repo-only and gap-ledger packets as not
applicable; their seam-budget `run_status` is not a diff-completeness
authority.
Review-comments is the bounded review consumer described below.

The review-comments projection is the next bounded consumer. When invoked with
`--check-output PATH`, it consumes the producer-generated check JSON and copies
the typed outcome into an `analysis_outcome` envelope. It does not rerun the
producer or infer completeness from review-comment counts. Incomplete and
unsupported outcomes set the review report status to `incomplete`, retain every
limitation and recovery route, and must not become a clean or zero-finding
claim. Without `--check-output`, the existing limited-diff scope remains a
legacy scope-only report with no fabricated outcome. Gap-ledger-only rendering
also remains scope-only because it has no diff-analysis denominator. An
explicit artifact must be the canonical producer envelope, including its
schema version, tool, mode, root, base, summary, findings, and typed outcome;
the declared completeness must agree with the closed outcome kind. The xtask
wrapper still uses the legacy empty packet only when no producer artifact was
requested.

## Non-Goals

The outcome describes static analysis completeness only. It does not claim
runtime execution, test adequacy, mutation results, correctness, or merge
readiness. Unsupported combined/conflicted input remains unsupported; the
projection does not analyze those regions.

## Acceptance Examples

- combined hunk and conflict-marker parser limitations survive into the
  pipeline outcome;
- a changed source file absent from the working tree (sparse checkout or
  local delete) is a `changed_file_absent_from_worktree` limitation and a
  `partial_with_limitations` outcome, not a complete `no_static_path`
  finding; review-comments names the dropped file the same way;
- ordinary zero-result input has a complete non-limitation kind distinct from
  unsupported or partial input;
- human and JSON output carry the same limitation kind and recovery route,
  and the producer's bounded detail when one is recorded (#14398);
- a scope that ripr does not analyze by design, where nothing failed (a
  changed file in a language without an adapter, verifier-only contract or
  proof text, a changed proof harness, a TypeScript test under a condition
  static analysis cannot evaluate), carries recovery `verify_separately`
  ("check these changes another way"), not `inspect_failure`, which stays
  for producer failures (#17623);
- a changed file that is out of reach until the repository or diff input
  changes (a Rust module no Cargo target compiles, an unresolvable
  `#[path]`, a non-UTF-8 file name, a binary or Git LFS pointer source)
  carries recovery `edit_source` ("edit the file or diff as described"),
  whose detail names the edit (#17623);
- TypeScript test files that register tests in shapes the extractor does not
  index (template-literal titles, loop-built tests) carry recovery
  `inspect_unindexed_tests` ("check the tests ripr could not index"), not
  `inspect_failure`, because nothing failed (#18347);
- gate and PR-evidence-summary consumers fail closed or disclose the same
  incomplete typed outcome rather than deriving a clean result from zero
  candidates;
- gate-decision ledger JSON and Markdown preserve and disclose the same typed
  incomplete outcome when a check-output or rendered records artifact is
  supplied;
- the outcome input identity is stable for identical diff bytes and does not
  contain an absolute checkout path;
- SARIF and diff-scoped badge output disclose an incomplete zero-result run;
  repo-scoped badges retain `analysis_complete = null` and
  `analysis_outcome = null` because no diff denominator exists.
- Gate and PR-evidence-summary consumers are covered by PR-B2.
- LSP analysis status and workspace/top-limitation status disclose the same
  typed outcome; incomplete input is never reported as `run_status = "full"`.
- Generated-CI preserves the canonical check artifact and forwards it to the
  review-comments projection; the generated agent workflow also publishes a
  named diff-scoped analysis-outcome artifact for `agent review-summary`.
  Agent receipts consume that artifact without rerunning analysis and preserve
  complete, incomplete, missing, malformed, stale, and identity-mismatched
  states. Agent packets copy the typed producer envelope when diff-scoped and
  explicitly mark repo-only and gap-ledger packets as not applicable; their
  seam-budget `run_status` is not a diff-completeness authority.

GitHub annotation output discloses advisory limitations that ride on a
complete outcome (for example `eol_only_churn`, #4952) as a leading
`ripr analysis limitations` notice naming the outcome kind and each
limitation's recovery. The notice is a disclosure, not a scope reduction:
the `ripr analysis incomplete` warning does not fire for a complete
outcome, with or without findings, and an empty complete stream still
prints its clean-result notice. This is pinned by
`output::github::tests::render_discloses_complete_outcome_advisory_limitations`
and
`output::github::tests::render_discloses_empty_complete_outcome_advisory_limitations`
(#10520).

Review-comments complete, partial, and unsupported producer-backed fixtures
preserve the typed kind, completeness, limitation, and recovery route in JSON
and Markdown. Missing or malformed producer output is an error rather than a
silent legacy fallback; a complete zero-finding outcome remains advisory and
an incomplete outcome is explicitly not clean. Generated-CI is covered by the
canonical check artifact and workflow forwarding described above. The agent
review-summary and receipt slices require the producer artifact, preserve the
typed envelope and semantic identity, and never fabricate a replacement
outcome. Agent packet fixtures cover complete zero, incomplete/unsupported,
and repo-only not-applicable projections without conflating `run_status` with
diff completeness.

Current PR-A proof is anchored by
`analysis::pipeline::tests::diff_pipeline_projects_parser_limitation_and_distinguishes_complete_zero`
and
`output::json::tests::typed_incomplete_outcome_matches_human_and_json_projection`.
PR-B1 adds
`output::sarif::tests::sarif_discloses_incomplete_zero_finding_outcome_at_run_level`
and
`output::badge::tests::incomplete_zero_finding_diff_is_not_a_green_badge`.
A diff-scoped badge whose outcome is `no_scope`, `no_changed_lines`, or
`no_behavioral_candidates` shows a yellow warning naming that kind, not a green
`0`; `complete_no_findings` keeps the green zero. This is pinned by
`output::badge::tests::no_subject_badges_do_not_claim_a_clean_zero`.

## Required Evidence

- parser and language-adapter limitations reach one typed pipeline outcome;
- complete zero-result and incomplete zero-result fixtures remain distinct;
- human and JSON projections disclose the same typed kind, bounded detail and
  recovery route;
- stable outcome identity excludes absolute checkout paths;
- SARIF run-level and diff-scoped badge projections disclose the typed outcome
  and fail closed for incomplete zero-result input.
- GitHub annotations disclose complete-outcome advisory limitations as a
  leading `ripr analysis limitations` notice on both the with-findings and
  empty complete branches (#10520).
- Gate and PR-evidence-summary projections are covered by PR-B2.
- LSP status, workspace status, top limitation, and diagnostic severity retain
  the typed outcome and suppress full-run repair authority for incomplete
  input.
- Generated-CI canonical-artifact publication and workflow forwarding are
  covered by this slice through `xtask/src/reports/pr_evidence.rs`,
  `crates/ripr/src/cli/commands/init.rs`, and the generated-workflow fixtures
  `commands::tests::init_generated_github_workflow_matches_smoke_fixture` and
  `commands::tests::init_generated_github_workflow_is_advisory`. Direct
  producer coverage includes
  `pr_evidence::tests::run_ripr_check_uses_fake_binary_success_output`,
  `pr_evidence::tests::run_ripr_check_reports_fake_binary_failure`,
  `pr_evidence::tests::run_ripr_check_reports_fake_binary_timeout`,
  `pr_evidence::tests::write_pr_evidence_writes_error_packet_when_check_fails`,
  `pr_evidence::tests::write_and_check_packet_in_git_repo`, and
  `pr_evidence::tests::stale_check_artifact_is_removed_before_revision_setup_failure`;
  generated agent workflow and review-summary parity are covered by their named
  artifact fixtures; agent packet fixtures cover the producer envelope and
  explicit repo-only non-applicability.

## Test Mapping

`crates/ripr/tests/attribute_edits.rs` checks the unjudged attribute
limitation (#21700) against the inert set, reordering, renaming, added items
and test-only edits.
`fixtures/rust_attribute_edit_not_judged` holds its rendered JSON and human
output.

`cli::commands::check::tests::zero_findings_hedge_names_config_excluded_rust_instead_of_diff_validity`
runs a valid Rust diff through the check producer with Rust disabled, asserts
the nonempty changed-file subject and partial zero outcome, then exercises the
production Agent render dispatcher. The companion
`agent_dispatch_never_completes_incomplete_empty_or_exposed_reports` covers
partial, unsupported and failed producer outcomes with empty and all-exposed
findings. `agent_dispatch_keeps_partial_gaps_and_complete_controls` preserves
retained gap navigation and complete empty, exposed and gap controls (#13138).

`cli_smoke::unsupported_check_exit::check_json_outcome_exit_preserves_subject_and_coverage`
executes named-file and stdin inputs with literal complete, partial, empty,
garbage and truncated-section outcomes, independently hashed input identity,
coverage counts and nonempty retained finding coordinates.
`unsupported_check_keeps_rendered_formats_and_repo_scope` covers human, SARIF,
native/Shields badge reports and the repo-only agent packet control;
`check_json_malformed_options_remain_empty_exit_two` separates usage failure.
`cli_smoke::unsupported_diff_exit::diff_json_outcomes_preserve_report_and_exit_contract`
executes committed complete, empty, usable partial, conflict and mixed subjects
with literal outcome/status/count/coordinate expectations and independently
hashed Git input. `diff_human_unsupported_and_usage_keep_stream_contracts`
separates the original human report, usage error and operational refusal;
`diff_discovery_names_unsupported_and_partial_exits` checks actual machine and
human command discovery. Absolute-root seam path parity remains outside this
exit mapping and is tracked in #7797.

The focused pipeline and JSON/human parity tests above cover limitation
propagation, complete-versus-incomplete zero-result behavior, and shared
projection facts. PR-B1's focused SARIF and badge fixtures cover the
incomplete zero-result downgrade and run-level disclosure. PR-B2's gate and
PR-summary typed-envelope fixtures cover fail-closed consumption and summary
preservation across `crates/ripr/src/output/gate/`,
`crates/ripr/src/app/pr_summary/`, and the xtask compatibility route. The
gate-decision-ledger round-trip fixture covers preservation in both JSON and
Markdown when a rendered ledger is consumed as records. PR-C's
LSP fixtures cover complete-versus-unsupported zero, status/top-limitation
parity, and precedence over stale and partial states. The fixture goldens
under `fixtures/` cover the additive JSON, human, and changelog output
projection across the existing language and edge-case corpus; `cargo xtask
goldens check` is the drift gate.

Review-comments parity is covered by
`output::review_comments::tests::review_comments_projects_typed_outcome_without_strengthening_incomplete_input`
and
`output::review_comments::tests::review_comments_projects_complete_zero_outcome_as_advisory`.
The CLI `--check-output` loader and mutual-exclusion parser tests cover the
fail-closed artifact boundary; the review-comments schema and xtask forwarding
surface carry the same envelope without changing the legacy gap-ledger route.

## Implementation Mapping

The producer contract is implemented in
`crates/ripr-contract/src/analysis_outcome.rs`; parser-to-pipeline projection is in
`crates/ripr/src/analysis/` and `crates/ripr/src/analysis/pipeline.rs`.
Human rendering is in `crates/ripr/src/output/human.rs`, while JSON/status
projection is in `crates/ripr/src/output/json/` and the related output
builders. PR-B1 projects the DTO in `crates/ripr/src/output/sarif.rs` and
`crates/ripr/src/output/badge/`. PR-B2 consumes it in
`crates/ripr/src/output/gate/input.rs`,
`crates/ripr/src/output/gap_decision_ledger.rs`, and the shared
`crates/ripr/src/app/pr_summary/` owner; xtask delegates through that API.
PR-C projects the DTO through `crates/ripr/src/lsp/state.rs`,
`crates/ripr/src/lsp/diagnostics.rs`, and `crates/ripr/src/lsp/backend.rs`.
`docs/OUTPUT_SCHEMA.md` records the wire shape. Generated-CI preserves the
raw producer artifact through `xtask/src/reports/pr_evidence.rs`, forwards it
from the CI workflows, and emits the same handoff from the generated workflow
in `crates/ripr/src/cli/commands/init.rs`. The producer's success, failure,
timeout, packet-validation, and
stale-artifact setup tests are mapped directly in the traceability ledger.
The generated agent workflow records the same diff-scoped producer envelope at
`target/ripr/workflow/analysis-outcome.json`, and `agent_review_summary`
consumes it as typed data. Diff-backed agent packets receive the typed outcome
from `CheckOutput`; repo-only and gap-ledger packet routes disclose that no
diff denominator applies, without rerunning analysis.
Review-comments consumes the DTO in `crates/ripr/src/cli/commands.rs` and
projects it through `crates/ripr/src/output/review_comments.rs`; the wire
contract is defined in `schemas/ripr/review-comments.schema.json` and the
xtask wrapper forwards `--check-output`.

## Metrics

The typed outcome exposes changed-file, changed-line, candidate-line, probe,
finding, limitation, and semantic-digest fields. `analysis_complete` is a
derived projection of the closed outcome kind; no independent completeness
metric is introduced by PR A, PR-B2, or PR-C.
