# RIPR-SPEC-0219: Labeled Rust verdict corpus

Status: proposed

Owner: product-eval

Created: 2026-10-04

Linked proposal:

- None yet

Linked ADRs:

- None yet

Linked plan:

- None yet

Linked issues:

- None yet

Linked PRs:

- None yet

Support-tier impact:

- None. The corpus measures verdict accuracy on named cases. It does not
  promote a language, editor surface, gate, or public support claim.
- Claim boundaries remain governed by
  [support tiers](../status/SUPPORT_TIERS.md).

Policy impact:

- Register this spec in `policy/doc-artifacts.toml` and
  `.ripr/traceability.toml`.
- Add `fixtures/rust-verdict-corpus` to the manifest-only fixture set.
- Retained upstream Rust files are stored as `<name>.rs.txt`, byte-identical
  to upstream, and get their `.rs` name back only in the run-owned copy. The
  vendored code is fixture data: it adds no workspace Rust, no lint or
  process-policy allowlist rows, and no lines to the PR diff-scope budget.
- No new crates, binaries, dependencies, network allowlist rows, process
  spawn sites, or support-tier changes. The harness reuses the fixture
  runner's ripr build and process owner.

## Problem

Trust in a ripr verdict has been argued from anecdotes: one serde loop that
ripr refused, one report that said "no static test path" beside 81 related
tests. Existing judged panels
([RIPR-SPEC-0092](RIPR-SPEC-0092-python-judged-pr-panel.md) for Python, the
Rust judged-behavior panel seed) fix the vocabulary of both error directions
but carry synthetic or unjudged Rust subjects. Nothing measures how often
ripr's Rust verdict is wrong on real tests whose behavior has been worked
out, so a fix to one verdict cannot show it did not break another.

## Behavior

`fixtures/rust-verdict-corpus/` (`ripr_verdict_corpus.v1`) holds
subjects and cases. `corpus.json` carries only the corpus header; each
subject is `subjects/<subject_id>.json` beside its retained files and each
case is `cases/<case_id>.json` beside its `cases/<case_id>.diff`. A record
file must be named after the id it holds, a case's `diff` must be its own,
and `validate` names any other file in `cases/` or `subjects/`, and records load in file-name order. One file per
record lets parallel PRs add cases without editing a shared array, and the
corpus carries no version line that every PR would bump.

Each JSON object in the header, subject, case and expected row files must
have unique keys, including after escape decoding. The loader checks the
header kind and version and decodes each typed record at its own file.
A case requires its runtime label even when a labeling observation exists.
Expected rows enter only when the committed report is read.

A subject has an `origin`. An `upstream` subject (the default) is one
pinned upstream repository: URL, 40-hex commit, version label, license, an
optional reference into the shared Rust corpus manifest (`corpus_version`
`2026-10-04.1`), and the retained excerpt files under `subjects/<id>/` with
their sha256. Retained files are byte-identical to the upstream commit and
include its license files.

An `authored` subject is a small crate written for this corpus to fill a
verdict, probe-family, test-shape or test-library oracle cell the upstream
cases leave empty. Its id starts
with `authored-` (an upstream id may not), it carries no upstream URL,
commit, or shared-corpus reference, its license is this repository's
(`MIT OR Apache-2.0`), it retains no license file of its own, and the whole
crate is retained. Its cases carry runtime truth exactly as upstream cases
do, with the whole stored crate standing in for the pinned checkout.
Authored cases are chosen to fill cells, so their rates are not real-world
rates: the report gives the false-verdict, false-actionable, false-exposed,
false-silent, ideal, and abstention rates again per origin under
`by_origin`, and a row names its origin.

A case is one edit in one subject: a unified diff under `cases/`, the
anchored file and line the diff adds, the edit kind, behavior family, test
shape, an optional hard-case note, the truth label, the expected verdicts,
written reasoning, and what ripr reported when the case was labeled.

Truth is runtime evidence. The edit was applied to the full pinned checkout
and the crate's own test command run. For a `behavior_preserving_rewrite`
the edit keeps tests green and each listed mutant of the edited expression
was applied on top; for a `behavior_change` the edit is its own single
mutant. A mutant counts as detected (`tests_failed`) when the test command
fails after compiling.
Each mutant carries a written equivalence review. A test kill names the
failing test exactly (other failing tests go in the review). Existing
`tests_failed` labels default to this kind. A compiled test command that
exits on an unhandled failure before the runner reports a failing test may
instead record `kill_kind: "process"`, a null `failing_test`, and the
observed process failure in the review. It counts as command-level
discrimination. A compiler diagnostic supplies no runtime outcome. A mutant of a
`behavior_preserving_rewrite` also carries `mutated_line`: the trimmed anchor
line with the mutant applied, empty when the mutant removes the statement.
`replacement` stays the human-readable description; `mutated_line` is what a
replay writes, so no tool has to guess which span a replacement stands for.
A `behavior_change` mutant has no `mutated_line`, because it is the edit.
A mutant that is equivalent in the pinned build cannot carry truth: its
passing tests show nothing about a missing discriminator. A reported miss
that turns out equivalent is replaced by a non-equivalent mutant of the same
expression, or the line is left out. Truth runs in a build that compiles
the anchored line and enables the features its behavior depends on; a mutant
in code a feature gate leaves out is not evidence. Each case records the
toolchain and test command its truth ran under.
Truth derives from how many mutants failed the tests: all is `discriminated`, none is
`not_discriminated`, otherwise `partially_discriminated`.

Expected verdicts follow one table the validator enforces:

| Truth | Ideal | Acceptable |
| --- | --- | --- |
| discriminated | credited | credited, limited, silent |
| partially_discriminated | gap | gap, limited |
| not_discriminated | gap | gap, limited |

The observed verdict reads only candidate-current findings on the anchor:
`exposed` is credited; a named `static_limit_kind` or a `no_static_path`,
`infection_unknown`, `propagation_unknown`, or `static_unknown` class is
limited, except that a `no_static_path` finding with no named limit whose reach
summary ends `(unreferenced in workspace)` is a gap: the workspace names the
owner nowhere (no caller, alias, doctest, macro block or language-dispatch
clause), so no test can run it. The classifier withholds the marker when the index does not span the
workspace, and from
`main`, build scripts, `bin` targets, lexical-fallback files, foreign-ABI
(`extern`) signatures, owners whose name appears as a whole word anywhere else
in the workspace (including qualified calls such as `Self::f`), and owners or
`impl` blocks carrying any attribute other than `inline`, `must_use`, `doc`,
lint levels, `deprecated`, `cold`, `track_caller` or `rustfmt` (so
`no_mangle`, `export_name`, `wasm_bindgen`, `ctor` and `proc_macro*` owners stay
limited). Any other class is a gap; no anchored
finding is silent. When the
anchor is a changed single-line `let`, RIPR-SPEC-0157 moves ripr's probe to
the predicate that uses the binding, so the projection also reads
candidate-current findings in the anchor file whose evidence carries
``binding_predicate_relation: changed binding `<name>` `` for the binding the
anchor declares, with the anchor's initializer as the new initializer, and
the row records `followed_retarget`. The case keeps the line its diff adds as
its anchor. Only a plain `let name` (optionally `mut`) is followed; patterns
fail closed. This couples the projection to the wording of that evidence
line: a wording change stops the following, and a retargeting case then
reads silent until the projection is updated. A gap on
the line outranks credit, and credit outranks a limit. The per-finding
reading mirrors the human "Start here" triage. The line-level precedence is
this corpus's own policy, not triage's ranking: triage orders findings to
pick where to start, while the corpus asks which verdict a developer reading
the line would act on, and a gap there routes repair work.

Each case scores as `ideal`, `abstained` (acceptable but not ideal),
`false_actionable` (a gap where tests discriminate), `false_exposed` (credit
where they do not fully), or `false_silent` (no verdict where they do not
fully).

Contradictions are internal to ripr's output and need no label:
`reach_yes_without_related_tests`, `no_static_path_with_related_tests`,
`exposed_without_discriminator`, `related_tests_listed_exceed_total`, and
summary counts that disagree with the findings list. Since #5424 a
`no_static_path` finding lists every test it examined with why each misses,
so `no_static_path_with_related_tests` counts only a listed test whose
relation ripr's reach stage treats as reaching the owner
(`RelationReason::establishes_reach`, #5335): `direct_owner_call`,
`helper_owner_call`, `re_export_chain_followed`, and
`assertion_target_affinity`, which diff mode emits only for owners without a
function. A removed line that sat on a line of a function item with a body
in the old file (from its first attribute or keyword to its closing brace)
and has no owner in the current tree was function-bodied, so that relation
is dropped for it (#20220). Removed lines that share a new-side line and
their text share one answer: a module-level row whose text repeats a removed
function line of the same hunk loses the relation too. Proximity, name, import, fixture, and seam-callee relations do not
reach. A relation string ripr does not recognize counts as reaching. The rule
reads the listed rows (at most eight, highest relation confidence first), so
a reaching row ranked below the window goes uncounted.

`cargo xtask verdict-corpus` has seven subcommands:

- `validate` checks the corpus offline: schema, record file names, subject
  digests and unlisted files, diff anchors, truth derived from mutant
  outcomes, and the label table.
- `report [--cases <id,...>] [--out <dir>]` copies each subject to a
  run-owned workspace under `target/ripr/verdict-corpus/<language>/`, applies the case
  diff with a strict patch reader that refuses drifted context, runs
  `ripr check --json` on the cases in parallel, and writes `report.json` and
  `report.md`. Both name the build that ran the cases (`analyzer_version`, the
  fixture binary's `--version` line, which carries the commit and a `-dirty`
  marker). Parent workers parallelize cases; each analyzer child uses one
  worker per Rayon pool and its own cache through a child-only environment overlay.
  This does not change the parent pool or interactive CLI defaults.
  It refuses an `--out` inside the expected directory.
- `check [--cases <id,...>] [--out <dir>]` does the same and fails, naming
  each case, when a row differs from
  `fixtures/rust-verdict-corpus/expected/rows/<case_id>.json`. A
  whole-corpus run also fails when a row file is missing or `expected/`
  holds any other file, including a `summary.json`: the summary is derived
  from the rows, never committed. `--cases` compares only the named rows, for the inner loop
  while writing a case.
- `check-all` runs `check` on every `fixtures/<language>-verdict-corpus`
  directory, found by name, and fails if any drifts or a corpus directory
  has no `corpus.json`. Reports for languages other than Rust nest under
  `target/ripr/reports/verdict-corpus/<language>/`.
- `check-affected` is a local check over supplied changed paths. It reports
  the selected languages and identifies omitted corpora as unrun. A change
  to the shared record parser, scorer, fixture preparation, process runner
  or xtask entrypoint selects every discovered corpus. For example, removing
  `lang-perl` from the Rust fixture builder affects the Perl corpus. The
  protected Rust gate continues to run `check-all`.
- `bless` runs the whole corpus and replaces `expected/` with one row file
  per case.
- `split` moves a one-file `corpus.json`'s subjects and cases into record
  files and drops its `corpus_version`, skipping records that already exist
  with the same content and naming any that differ.
- `relabel [--sample <n> [--seed <s>] | --case <id>...] [--checkouts <dir>]
  [--repeat <k>] [--timeout-secs <t>] [--out <dir>] [--work-dir <dir>]`
  re-derives truth instead of trusting it. For each selected case it copies
  the subject to a run-owned tree, runs the case's own `cargo test` command
  on the unedited tree (which must pass), on the edit (which must pass for a
  rewrite and is the mutant for a behavior change), and on each mutant's
  `mutated_line` written over the anchor, each `--repeat` times (default 2).
  It fails when an outcome or the named failing test drifts from the label,
  when the replayed outcomes derive a different truth, when a mutant does not
  compile, times out, or equals the edited line, when repeated runs disagree,
  when `rustc --version` differs from the labeled toolchain, and when a
  run that exits zero executed no test. A failed run counts as a test
  failure only when a test failed, a test binary stopped without its
  result, or cargo reports a test binary exiting nonzero; any other failure
  after every binary passed (rustdoc failing before any doctest ran) is a
  build failure. Upstream excerpts replay only from a
  full checkout at the pinned commit, with no local changes or untracked
  files, under `--checkouts <dir>/<subject_id>`; without one they are listed
  as not replayed, never counted as passing. Only the checkout's tracked
  files (`git ls-files`) are copied, so ignored local files cannot change a
  replay; a tracked symlink that resolves outside the checkout's tracked
  paths, through any chain of links, or that does not resolve, is refused,
  and so is a submodule. Cargo resolves dependencies offline (`CARGO_NET_OFFLINE=true`),
  so a checkout's dependencies must already be in the cargo cache (`cargo
  fetch`); authored subjects that pin a registry crate retain a hash-checked
  `Cargo.lock`, which relabel copies and honors with `--locked`.
  The command adds no network access of its own, but a subject's
  build scripts and tests run unsandboxed. `RUSTC` and `RUSTDOC` point at
  the rustup proxies, so doctests also run on the labeled toolchain; the
  caller's wrappers, `RUSTC_BOOTSTRAP`, and `RUSTFLAGS`-family variables are
  cleared, and the empty `RUSTFLAGS` family also overrides config-file
  rustflags. The test
  command may not pass `--manifest-path`, `--target-dir`, `--config`,
  `--no-run`, or a short flag bundling `-Z` or `-C` before `--`, nor
  `--list`, `--format`, or `--quiet` to the test binary; `validate` refuses
  such a command too. `--sample` picks a deterministic subset, for the same
  set of checkouts, ordered by sha256 of the seed and case id, so a
  scheduled run can rotate seeds through the corpus; `--case` inspects only
  the selected cases' checkouts. It writes `relabel.json`
  (`schema_version` `ripr_verdict_corpus_relabel.v2`) recording `git_head`
  (the enclosing checkout's HEAD, or null when git cannot name it) and
  `corpus_digest` (sha256 of every regular file under `cases/` and
  `subjects/`, in UTF-8 relative-path order; a non-UTF-8 name is refused so
  a replacement character cannot hide another file) so the receipt
  identifies the corpus state it replayed, and never clones, fetches, or
  edits the corpus. Subject
  trees live under a per-process directory, so concurrent runs sharing a
  `--work-dir` do not clear each other's trees.

  Known limits: failing-test names match by `::` suffix across all test
  binaries; a binary that aborts (a stack overflow, `process::exit`) names
  no failing test, so only its failed outcome is checked; cargo stops at the
  first failing binary, so a labeled test in a later binary reads as not
  failing (fail-closed); a doctest name contains spaces and cannot be a
  `failing_test`; the short-flag check also refuses an attached value
  containing `Z` or `C` (`-pZstd`), so use the long form; the default
  `--work-dir` sits under this repository's `target`, so this repository's
  `.cargo/config.toml` applies to subject builds; other caller `CARGO_*`
  settings such as `CARGO_PROFILE_*` overflow checks still reach the subject
  build; and a killed run leaves its per-process tree directory behind.


The required Rust gate runs `check-all` at Draft -> Ready and on main
pushes, so every language's corpus gates without a workflow change. Truth labels are stored with each case, so no CI job reruns
mutants.

The report states false-verdict, false-actionable (over discriminated
cases), false-exposed and false-silent (over the rest), ideal, abstention,
avoidable-abstention, missed-credit (discriminated rows that abstain, over
discriminated rows), and contradiction rates as exact fractions, the verdict
rates again per subject origin, and one row per case with its origin, sorted
anchored-finding stop reasons (an explicit empty array when there are none),
and a `changed_since_labeling` flag.

When a case sets `record_evidence` to true, its row includes
`observed_evidence`. The same anchored findings that determine the verdict
supply two sorted sets, `static_limit_kinds` from `static_limit_kind` and
`missing_discriminators` from each `activation.missing_discriminators[].value`.
Both arrays appear even when empty. This lets a case distinguish a named
limit from silence on `no_static_path`, or check the exact assertion a
repair suggests (#10617). The sets do not change verdicts or scores.
Other cases omit the field.

A case can independently set `record_reach` to true. Its `observed_reach`
array pairs each anchored finding's reach state and summary with its total
related-test count. The projection rejects missing values and sorts and
deduplicates the triples. This keeps a claim of possible reach under
`dynamic_dispatch` distinct from a claim of no reach, even when neither
finding has related tests (RIPR-SPEC-0201 examples 7 and 8).

Every consumer deriving a report from committed rows first checks each row's
subject, truth, origin, anchor, ideal verdict, packet provenance, evidence
selection and scored outcome against its case and subject definitions. Missing or extra rows and
missing subjects fail; inconsistent rows are rejected, never silently corrected
or excluded from denominators. Public-proof receipts and scoreboard populations
use this same corpus-owned check.

Scoreboard case populations carry the case's `origin`, `truth`, `outcome`,
`abstention_expected`, sorted `classification_cluster`, and sorted
RIPR-SPEC-0411 `stop_reasons` tuple as additive slice metadata. An explicit
empty classification or stop-reason tuple is observed evidence; a missing field
is incomplete metadata.
Baseline comparison reports origin, classification-cluster and stop-reason
cluster rates separately for unchanged fixed-cohort cases and for added or
removed cases. The unchanged cohort stays anchored to its baseline slice: when
an analyzer improvement moves a case out of a cluster, its current contribution
still counts in the baseline cohort rather than shrinking that cohort's
denominator. Added cases must never replace or dilute the fixed cohort; when
either side lacks complete slice metadata, the comparison says so rather than
fabricating a slice. It establishes record consistency, not fresh analyzer
execution, retained-byte validation or independent re-adjudication of jointly
changed definitions and observations. The scoreboard retains its additional
source-byte, oracle and comparison-identity validation.

The report splits abstentions into abstention-expected and avoidable
(#12766). A case expects its abstention when its tests catch the change
(truth `discriminated`, ideal `credited`), it cites at least one spec
example, every example it cites requires an abstention, and its
`acceptable_verdicts` include `limited`. An example requires an abstention
when its `## Acceptance Examples` item opens with the structured marker
`[abstain]` (`3. [abstain] Accept: ...`, or ``- example `slug`: [abstain]
...``), or when it is an abstaining `Reject` item. The marker is the spec
author's statement that every row the example describes must abstain (a
named limitation, an `*_unknown` stop, or zero findings for code that is not
production); it counts only as the item's first token. An example that
describes both an abstaining row and a credited one is split first, so each
example pins one outcome (#12766: RIPR-SPEC-0153 examples 6 and 7 gained
examples 10 and 11, and RIPR-SPEC-0154 example 3 gained example 7). A case
whose cited examples all require an abstention but reads `credited` fails
`verdict-corpus check` and the committed-row load: either the analyzer broke
the spec or the example has to be split. An abstaining Reject item's `##
Acceptance Examples` entry opens with the word `Reject` followed by `:`, a
space or `(`, and its text (continuation lines included) pins the outcome as
unresolved with one of a fixed set of phrases: `stays unresolved`, ``stays
`infection_unknown` ``, ``stays `propagation_unknown` ``, ``stays
`static_unknown` ``, `keeps the operand unknown`, `does not resolve` or
`earlier stop is kept`. A Reject item that only forbids one route to credit
(`the relation through a comment/string-only use`) does not count, because
the tests may still catch the change through another route (#13940 review).
An example that requires an abstention withholds the credit that would resolve the
row, and with credit ruled out only `limited`/`silent` remain, so analyzer
work can only remove that abstention by breaking the spec. When the tests miss the change, a gap still
obeys the example, so that abstention stays avoidable. The row then
carries `abstention_expected: true`, and `avoidable_abstention_rate` counts
the abstained rows without it over all cases. Because the denominator is the
same, the abstention-expected share is `abstention_rate` minus
`avoidable_abstention_rate`. Truth labels and scoring do not change: such a
row still scores `abstained`, and the flag never makes an abstention ideal.
The dx scoreboard re-derives the flag from the case and the specs when it
loads the rows. Its per-case identity for the avoidable rate binds the flag,
so a case whose citation comes to require an abstention reads as a changed
definition, not as an analyzer improvement.
The dx scoreboard puts the abstention bar on the avoidable rate
(`trust.verdict_corpus_avoidable_abstention`, target 0.28). The bar started
at 0.20 and moved to 0.28 on measured evidence (#12766): on 871 rows, 0.20
needs 102 sound flips, and analyzer slices have landed 3 to 6 sound rows each.
Only 124 of the 276 avoidable rows are credit-side; the other 152 are rows the
tests miss, where a flip is a gap claim, the actionable direction a false
positive hurts most. So 0.20 means flipping 82% of the credit-side rows or
making gap claims. 0.28 is about 33 flips. The bar is lowered again whenever landed slices pass it; it is
never raised to absorb a regression (a dx-scoreboard population
test pins the target to one constant, so any move is a reviewed edit there). It keeps the total
(`trust.verdict_corpus_abstention`) visible and ratcheted, and its target is
the avoidable bar plus the abstention-expected share, rounded down: 0.0128
when the split landed (0.21), 39/862 = 0.0452 once `[abstain]`-marked
examples counted (#12766, 0.24), and 0.28 + 39/871 = 0.3248 with the revised
bar (0.32). A change to that share recomputes the total's target the same
way; the avoidable bar does not move with it.

The contradiction rate counts candidate-current findings across each case's
whole `ripr check` run, not only the anchor line, because a
self-contradicting finding anywhere is an internal inconsistency.
`contradictions_by_code` uses the same unit: findings carrying each code,
plus one per run for a summary-count code. A row's `contradictions` lists
the distinct codes seen in that case's run, and its `findings_scored`,
`findings_contradicted` and `contradiction_counts` hold that run's share of
the corpus counts. The summary is therefore a function of the rows: the dx
scoreboard (`verdict-corpus:` sources) and the public proof receipt derive
it from the committed rows, so parallel case PRs share no line.

The derived report is not a run, so it names no analyzer build, and no
committed file binds the rows to a revision: a recorded revision would be a
pre-squash branch commit after merge, and a row digest would put one shared
line back into every case PR. What ties the committed rows to a build is
`verdict-corpus check-all` in the Rust gates job, which re-runs every case
against the analyzer of the tree under test and fails on any moved row. The
public proof page states that chain instead of a recorded identity (#6618).

For a verdict-corpus population with a nonzero denominator, the Public Proof
verdict table and shortfall prose compute percentages from the exact numerator
and denominator. They round once to one decimal place, rounding halfway values
up. The JSON receipt and scoreboard retain their rate definitions.

A live case is scored only when its `ripr check --json` output establishes
the measurement (#11272). The harness fixes two facts before ripr runs: the
language the case's anchor file dispatches to, and the digest of the diff
bytes it hands over. The output must then carry an `analysis_outcome` whose
kind is `complete_with_findings`, `complete_no_findings`,
`no_behavioral_candidates` or `partial_with_limitations`, whose
`identity.input_identity` equals `sha256:` plus that digest, and whose
`summary.changed_files_by_language` routes the diff to the expected language
exactly once. Empty findings, exit code 0, an enabled configuration, the
adapter's own file count and the absence of a `language_runs` row (a
successful run is omitted by design) are not completion evidence. A missing
block, another language's output, a stale or unbound digest, duplicate routing
and the outcomes `no_scope`, `no_changed_lines`, `unsupported_input` and
`analysis_failed` fail the run as an unestablished measurement; they are never
a silent verdict. An explicit non-`ok` Perl `language_runs` row for a packet
case keeps its own refusal, and a sibling language's row is left in the output.
The output must also carry the producer's `language_completeness` projection
(#11272) with exactly one row for the expected language whose `status` is
`complete`, `complete_zero` or `partial`. The aggregate outcome can read
complete while a sibling language supplied the evidence; the per-language row
says the expected language's own adapter ran. A missing projection, no single
row for that language, or a row that is `unavailable`, `invalid`, `failed`,
`unsupported`, `not_selected` or `no_current_scope` fails the run as an
unestablished measurement. This reads the existing producer outcome and view
and does not add a field or change `language_runs`.

### Spec-example coverage

The coverage unit is one numbered item (`1. `, `2. `, ...) written at the
start of a line under a spec's `## Acceptance Examples` heading, up to the
next second-level heading, outside fenced code. Its id is
`RIPR-SPEC-NNNN#K`, where K is the item's own number.

A case may carry an optional `spec_examples` array of those ids: the
examples whose behavior its diff and runtime truth label. `validate`
rejects an id that is not `RIPR-SPEC-NNNN#K` (K positive, no leading zero),
a spec with no `docs/specs` file, a K that is not a numbered acceptance
example of that spec, a citation of an out-of-scope spec, and an id cited
twice by one case.

`fixtures/rust-verdict-corpus/spec-coverage.toml`
(`ripr_verdict_corpus_spec_coverage.v1`) is the ledger:

- `[[spec]]` names every spec with at least one numbered acceptance
  example, with `scope = "in"` or `scope = "out"`; an out-of-scope spec
  needs a one-line `reason`. In scope means the examples describe Rust
  analyzer verdict, oracle, probe or test-shape behavior that a corpus case
  (a Rust diff plus runtime mutant truth) can label. Output formats, CLI,
  editor, CI, agent, MCP, evaluation tooling, policy and non-Rust-language
  specs are out.
- `[[spec.waived]]` (`example`, `reason`) removes one example of an
  in-scope spec from the denominator when no corpus case can label it, for
  example a dead write where every mutant is equivalent
  (RIPR-SPEC-0228 examples 10 and 11).
- `[[unmeasured]]` (`id`, `reason`) lists in-scope specs whose acceptance
  examples are prose, not numbered, reported as `unmeasured_specs` rather
  than counted. The list is maintained by hand: nothing detects an in-scope
  prose spec that is missing from it.
- `spec-examples.lock`, beside the ledger, lists the covered examples the gate protects: one `RIPR-SPEC-NNNN#<number or slug>` per line, sorted and unique (the loader rejects anything else). It replaced a single `floor` count, which every corpus PR edited and which could not tell a swap (one example lost, another gained) from no change (#9859).
- `spec-scopes/<RIPR-SPEC-NNNN>.toml`, beside the ledger, holds one spec entry per file (`id`, `scope`, `reason`, `waived`, or `unmeasured = true` with a `reason`), merged with the inline entries. New specs add a file instead of appending to the ledger tail, which parallel corpus PRs all edited. A file whose name differs from its `id`, a missing field, a non-`.toml` entry, or a spec named both inline and in a file fails `validate`; only an absent directory is optional (#9859).

`validate` fails when a spec with numbered examples is missing from the
ledger (a new spec cannot leave the denominator silently), when the ledger
names a spec that does not exist, scopes a spec with no numbered examples,
lists as unmeasured a spec that now has numbered examples, waives an
example that does not exist or without a reason, or waives an example a
case covers, and when the lock names an example no spec carries.

Covered examples are the in-scope, non-waived examples at least one case
cites. The report's `spec_example_coverage` section gives `coverage` as
covered over in-scope examples minus waived, `accounted` as covered plus
waived over in-scope examples, the in-scope, covered and waived example
counts, the in-scope and out-of-scope spec counts, `unmeasured_specs`, and
one row per in-scope spec with its in-scope examples, covered and waived
counts, and uncovered example numbers. Waived examples are never folded
into covered. `verdict-corpus report` fills that section after scoring.
`expected_report()` leaves it empty: its callers include tempdir corpora
that must not scan `docs/specs`. The dx-scoreboard metric
`trust.verdict_corpus_spec_example_coverage` reads the same `coverage`
rate from the committed corpus, the ledger, and `docs/specs` instead
(#7134). That producer runs corpus `validate` and `coverage_violations`
before emitting a rate, so an invalid case or ledger is a failed
instrument rather than a measured score. Specs come from the repository
that owns `fixtures/<corpus>/`; a corpus without that tree does not fall
back to CWD `docs/specs`.

`check` fails before running ripr when a locked example is no longer covered,
naming each lost example and the fix (restore the lost citation, or drop the
line from the lock with a reason when a case was deliberately retired). A
covered example the lock lacks passes and prints the lines to add, so a PR
that covers a new example adds one line at its sorted place and two such PRs
rarely touch the same line. `validate` applies the same lock gate without
running ripr; `report` prints the coverage without gating it. In CI the lock
is enforced by the xtask unit test
`committed_ledger_is_valid_and_locks_every_covered_example`, which the Rust gates
workflow's workspace nextest run executes.

Decisions:

- The unit is the numbered acceptance example because it is the smallest
  thing a spec already promises and names. Prose acceptance examples have
  no stable identity, so they are listed, not counted.
- Coverage counts citations, not verdict agreement. A covered example says
  the corpus can measure that behavior; the verdict rates say whether ripr
  gets it right. Folding the two would let a wrong verdict raise coverage.
- The ledger names every spec with numbered examples, including
  out-of-scope ones, so a new spec forces a scoping decision in review
  instead of silently shrinking or growing the denominator. Rescoping a spec
  out or adding a waiver shrinks the denominator without failing `check`;
  only the ledger and golden-report diffs show it, so review owns that
  decision. When unsure, a spec is scoped in, where it shows as uncovered
  work.
- Waivers are per example with a reason and are reported apart from
  covered, so `accounted` can reach 1.0 while `coverage` stays honest.
- The gate protects a committed count, not a rate, so adding a newly
  scoped spec (which lowers the rate) passes while removing a citation
  fails.

### Oracle accuracy

The verdict score cannot see a wrong related-test oracle that leaves the
line verdict unchanged: on RIPR-SPEC-0231 cases ripr reads `assert_ne!` as
`exact_value` / strong and the line still scores `ideal` (#6640). Oracle
accuracy measures that claim on its own axis.

A case may carry an optional `expected_oracle`:

```json
{ "kind": "relational_check", "strength": "weak", "test": "score_is_not_zero", "spec": "RIPR-SPEC-0231#1" }
```

`kind` is one of ripr's `oracle_kind` values (`exact_value`,
`exact_error_variant`, `whole_object_equality`, `snapshot`,
`relational_check`, `broad_error`, `smoke_only`, `mock_expectation`,
`guarded_result_match`, `unknown`). The usual strengths are `strong`, `medium`,
`weak` and `smoke`. A spec that gives a related test no recognizable
assertion may adopt the pair `unknown` / `unknown`, as in RIPR-SPEC-0243
example 7. An absent related test still scores `unobserved`.
The `test` field names the related test as ripr reports it (a
`module::` path prefix is accepted) and may be omitted only when the
subject has one asserting test, in which case every related test counts;
`spec` is the `RIPR-SPEC-NNNN#K` example that states the value. `validate`
rejects any other kind or strength, an empty `test`, an id that is not
`RIPR-SPEC-NNNN#K`, an example that is not a numbered acceptance example in
`docs/specs`, and unknown fields.

Observed: every distinct (test, `oracle_kind`, `oracle_strength`) entry in
`related_tests[]` of the case's anchored findings (the same findings the
verdict reads) for the labeled test. The scored claim is the entry with the
strongest strength; among entries of that strength the expected kind wins
when present, otherwise the first in sorted order. The row lists every
entry as `observed_all`. Scoring refuses, rather than scores, a label
that matches more than one reported test (by name, file and line), and a
label missing from findings whose `related_tests` the JSON capped below
`related_tests_total`: the first would score another test's reading and
the second a false `unobserved`.

Strength ranks `smoke` < `weak` < `medium` < `strong`; ripr's observed
`unknown` and `none` rank below `smoke`. Outcomes:

| Outcome | When |
| --- | --- |
| `match` | same strength and same kind |
| `overclaim` | observed strength ranks above expected, whatever the kind |
| `underclaim` | observed strength ranks below expected, whatever the kind |
| `kind_mismatch` | same strength, different kind |
| `unobserved` | no related-test entry for the labeled test |

The report's `oracle_accuracy` section gives `labeled`, `by_outcome`,
`oracle_accuracy` (match over labeled), `oracle_overclaim_rate` (overclaim
over labeled), and the committed `match_floor` and `overclaim_ceiling`;
each labeled row carries an `oracle` object (expected, `observed_kind`,
`observed_strength`, `observed_all`, `outcome`). These never enter
`false_verdict_rate` or any verdict rate.

The `known-false/<case>.toml` files of a corpus directory (`case`, `issue`,
`reason`; the file name is the case id, and an inline `[[known_false]]` table
in `spec-coverage.toml` is rejected so parallel fixes never share lines) list every false verdict the corpus still scores with its owning
issue. A whole-corpus `check` fails on a false row that is not listed and on a
listed row that is no longer false, so a bless cannot absorb a new false
verdict and a fixed row cannot return unnoticed. A `--case` subset is never
gated on it.

A diff cannot list its own regression (#10986). When the merge base is
readable (`RIPR_VERDICT_CORPUS_BASE`, else the merge base with `origin/main` or
`main`), a whole-corpus `check` also fails on a `known-false/<case>.toml` that
the diff adds for a row that was not a false verdict at the base. The entry
passes only with `accepted_growth = <issue>`, an accepted-cost issue that names
the case, and the case id in its `reason`. That keeps the acceptance a visible
line in the reviewed diff; the check cannot read the issue, so it makes growth
explicit and does not approve it. An entry already listed at the base, or for a
row already false there, is not growth. In a hosted run (`GITHUB_ACTIONS=true`)
an unreadable base fails; elsewhere it is reported as not established.

Missed credit, an `abstained` row whose truth is `discriminated` (tests that
catch the change while ripr says unknown), is accepted one row per block:
`missed-credit.toml` in the corpus directory holds `[[entry]]` blocks (`case`
and a `reason`), sorted by case and unique, with a blank line between blocks.
The count is derived from the entries, never stored, so PRs that add or
remove rows far apart in the sorted list touch different hunks and merge
cleanly; edits to adjacent blocks can still conflict, which is a bounded
reduction of the old shared-line hotspot, not its elimination (a
`missed_credit_ceiling` line in `spec-coverage.toml` is rejected). A
whole-corpus `check` fails on a missed-credit row without an entry, naming it
(a swap that keeps the count still fails), and equally fails when an
accepted row no longer misses credit, naming the entry to delete: the entries
must equal the blessed missed rows, so a stale entry fails early in `check-all`
rather than after the full test step (#10341). A fix deletes its own block,
which does not collide with concurrent fixes deleting other blocks. A `--case`
subset is never gated on it.

The `[oracle]` table of `spec-coverage.toml` holds `match_floor` and
`overclaim_ceiling`. `validate` requires the table once any case is
labeled and refuses a floor or ceiling above the labeled count. `check`
runs ripr, writes the report, then fails when matches fall below
`match_floor` or overclaims rise above `overclaim_ceiling`, naming the fix;
when matches rise or overclaims fall it passes and prints the tighter
number to commit. A `--case` subset reports its oracle rows but is never
gated on whole-corpus counts. A corpus without `spec-coverage.toml` has
nothing to gate a label with, so `validate` refuses `expected_oracle`
there. When the gate and the row comparison both fail, `check` reports
both. The summary's `oracle_accuracy` is derived
from the committed rows, as the verdict rates are, so the scoreboard reads
it without a committed summary file.

Decisions:

- The scored claim is the strongest entry because that is the reading a
  consumer sees: the "Strong oracle found" summary and the #5416
  unknown-not-a-gap rule both read the strongest related oracle. A custom
  helper that reports the call (strong) and its body (weak) for one test is
  therefore an overclaim. Rejected: score every entry, which would count
  one test twice.
- Strength decides before kind, so a stronger reading under another kind
  is an overclaim, not a kind mismatch: the strength grants credit.
- The rates are kept apart from the verdict rates because a correct
  verdict reached through a wrong oracle is still correct for the line,
  and an oracle error must not hide inside a verdict rate or inflate it.
- The gate sits in the existing ledger as an `[oracle]` table, since that
  file already holds the corpus's committed counts and its parser takes an
  optional table without a schema change. It protects counts (a floor and
  a ceiling) rather than rates, so labeling a new case that ripr gets wrong
  needs a reviewed ceiling edit, while a regression on an existing label
  fails.
- An observed `unknown` / `none` entry (ripr relates the test but reads no
  oracle) is an `underclaim`, not `unobserved`: ripr did report the test.
- RIPR-SPEC-0231 labels: the 28 `spec0231-*` cases carry the value each
  acceptance example adopts; the "(unchanged)" controls expect today's
  value. Example 8 states only "not `mock_expectation`" for
  `assert!(is_present())`; with step 9 closed by rule 5, no earlier step
  admits it (today's reading proves steps 1 to 8 do not), steps 10 to 12
  are for custom helpers and `.any()` membership, and step 13 reads a bare
  `assert!` as `relational_check` / weak, so that is the label. Like the
  RIPR-SPEC-0227 labels below, its `spec` cites the example the label
  measures; the spec's rules, not the example text, fix the value.
- RIPR-SPEC-0227 labels: it states `is_err()` and `Err(_)` are
  `broad_error` / weak, and its decision 2 reads a bare `unwrap_err()` as a
  weak `Err`-side oracle. Labeled are the `is_err()`-only tests outside the
  rule 3 and 3b side-flip credit (examples 3, 4, 5, 11 and 13, each naming
  the `is_err()` test) and the bare `unwrap_err()` test (example 7).
  `Ok`-side tests (examples 6, 8, 12) are left unlabeled because the spec
  calls them both `smoke_only` / smoke and "weak", and examples 1, 2 and 9
  because rule 3 and 3b exempt them from "weak" without stating a strength.
  Other specs' examples do not state a related-test kind and strength, so
  their cases stay unlabeled.

### Operator grid and false-credit traps

The `[grid]` table of `spec-coverage.toml` scores seven operator classes
(boundary, equality, logical, arithmetic, constant, return value, deletion)
against three truth states (credited, gap, partial). An operator comes from
a case's `behavior_family`; `[grid.operators]` names the cases whose family
describes a different edit than the one made. A case is a trap when its
subject or case id carries `trap` and runtime truth is not `discriminated`;
the same name with `discriminated` truth is its control. `check` fails when
covered cells fall below `cell_floor`, trap cases below `trap_floor`, or
ripr credits more traps than `false_credit_ceiling`. A `--cases` subset is
reported but never gated. `validate` does not run the grid.

## Required Evidence

- The committed corpus validates and contains both a `discriminated` and a
  `not_discriminated` case.
- Each validation rule rejects a tampered corpus.
- The scoring table, verdict projection, contradiction codes, and rate
  arithmetic are pinned by unit tests.
- The committed expected rows agree with the corpus labels row by row.
- A record file named after another id is refused; `split` reproduces the
  one-file corpus exactly; a moved, missing, or stale row and a leftover
  summary file are each named, and a `--cases` run compares only its rows.
- The summary derived from the committed rows equals the summary of the run
  that blessed them.
- The validator holds upstream subjects to a pinned URL, commit, and license
  file, and authored subjects to the `authored-` id prefix, no upstream
  provenance, no license file, and this repository's license; the report
  keeps authored rates apart from upstream rates. Relabeling a vendored
  excerpt as authored therefore means renaming the subject and every case
  that names it, which review sees; the validator cannot detect a rename
  that also strips the license file.

- Each spec-coverage validation rule rejects a tampered ledger or
  citation, the numbered-example reader handles continued and indented
  lines and specs without numbered items, and the lock gate fails on a lost
  example (including a swap that keeps the count), passes when every covered
  example is locked, and names the line to add for a new one; the lock file
  parser rejects unsorted, repeated and malformed lines.
- The committed ledger validates against `docs/specs` and its lock lists
  every covered example.
- Oracle outcome classification yields each of the five outcomes, the
  claim is the strongest entry, validation rejects unknown kinds and
  strengths and malformed labels, the oracle gate fails below the floor and
  above the ceiling and invites tightening, and oracle scores leave the
  verdict rates unchanged.
- Every `spec0231-*` case carries `expected_oracle`, and the expected
  report's match and overclaim counts equal the committed floor and
  ceiling.

## Non-Goals

- Running mutation testing, `cargo test`, or network access from `report`
  or `check`. Truth was established at labeling and is recorded; only
  `relabel` runs the test commands, on demand, with cargo offline; it does
  not sandbox the subject's own build scripts or tests.
- A population estimate. Rates describe these cases only.
- Replacing the judged panels or the shared Rust corpus; this corpus draws
  on the shared corpus pins where they exist.
- A diff-selected CI subset. An analyzer change can move any verdict, so
  selection by touched paths would pick the whole corpus for exactly the
  PRs that matter; the whole run is cheap enough to stay the CI tier.

## Acceptance Examples

- serde `format_u8` (`n >= 100` rewritten as `n > 99`): both boundary
  mutants fail `test_format_u8`, which checks all 256 values inside `loop`.
  ripr reports `reachable_unrevealed`, so the case scores
  `false_actionable`. A `static_limit` on the loop would score `abstained`.
- semver 1.0.23 `digit > b'9'` to `digit >= b'9'` (the first-run edit):
  four semver tests fail, so the tests discriminate the change. ripr 0.10's
  `reachable_unrevealed` would score `false_actionable`; the current
  `infection_unknown` scores `abstained`.
- itoa `remain > 9` rewritten as `remain >= 10`: the macro-generated tests
  still pass under both mutants, so a gap is ideal and ripr's
  `no_static_path` scores `abstained`.
- strsim `dacc84c` `src/lib.rs:195` `sim > 0.7`: the spot-check's `>=`
  miss is equivalent: no string pair up to 70 characters long gives a Jaro
  value of exactly 0.7. The case uses threshold shifts instead: 0.75 fails a
  test and 0.65 does not, so the truth is `partially_discriminated` and ripr's `weakly_exposed` scores
  `ideal`.
- authored `pricing-quote-total-field` (`subtotal + shipping` rewritten as
  `shipping + subtotal` in a struct literal): the only test asserting
  `total_cents` uses a free-shipping order, so dropping the shipping term
  passes while dropping the subtotal fails. The truth is
  `partially_discriminated`, and ripr's `exposed` scores `false_exposed`, in
  the authored rates only.
- authored `checkout-tax-self-computed-expected` (`subtotal * 8 / 100`
  rewritten as `subtotal * 2 * 4 / 100`): the only test's expected value is
  `sub + tax(sub)`, computed through the changed function, so every mutant
  passes and the truth is `not_discriminated`. ripr's `exposed` scores
  `false_exposed`, the self-computed expected value RIPR-SPEC-0004 and
  RIPR-SPEC-0035 say must not count as a strong oracle.
- authored `mined-doctest-only-read-u16` (`u16::from_be_bytes` rewritten
  as shifts): the only test is the function's doc example, which `cargo test`
  runs, so both byte-order mutants fail it and the truth is `discriminated`.
  ripr's `weakly_exposed` scores `false_actionable`. The shape is mined from
  bytes, where most `try_get_*` methods are pinned only by doc examples. Its
  twin `mined-doctest-ignored-read-u16-le` fences the example `ignore`, so
  nothing runs it and the same `weakly_exposed` scores `ideal`.
- authored `mined-macro-closure-header-length` (`*len as usize + 2`
  rewritten as `2 + *len as usize`): a `macro_rules!` test whose
  `assert_eq!` sits in a closure the generated body always calls, mined from
  httparse's `req!` tests. Both mutants fail it, so ripr's `weakly_exposed`
  scores `false_actionable`. The corpus's other test-generating macro
  cases (itoa) are `not_discriminated`.
- authored `mined-roundtrip-symmetric-mask` (`0x5a` rewritten as `90`): the
  only test masks twice and checks the payload comes back, which holds for
  every key, so the truth is `not_discriminated` and ripr's `static_unknown`
  scores `abstained`.
- authored `mined-debug-assert-only-oracle` (`b & 0x07` rewritten as
  `b % 8`): the test asserts only the output length, and the production
  `debug_assert!` on the index is what fails under both mutants, so the truth
  is `discriminated` under the debug test profile and does not hold under
  `--release`. ripr's `static_unknown` scores `abstained`.
- authored `mined-one-line-struct-literal-field` (`version: 1` rewritten as
  `version: 0x1` inside `Id { counter: .., version: .. }` on one line): the
  accessor assert pins the edited field. Before #6751 ripr's
  field-construction finding asked for a pin of the unedited `counter` and
  scored `false_actionable`, while its twin
  `mined-multi-line-struct-literal-field`, the same edit with one field per
  line, read `exposed` (#6731). Both now read `exposed` and score `ideal`, so
  the pair guards against the verdict depending on formatting again.
- bytesize `as_kb` division (`src/lib.rs:258`): ripr reports
  `no_static_path` and lists the same-file tests it examined, each with
  `no_call_path`; no listed test calls `as_kb`, so the row records no
  contradiction (#6580). semver `op()` at 1.0.23
  (`src/parse.rs:272`) carried `reach_yes_without_related_tests` until #5424
  named every examined test; its row now records no contradiction.

## Test Mapping

`xtask/src/reports/verdict_corpus_record_tests.rs` checks duplicate keys,
typed file diagnostics, byte digests and the boundary between runtime labels
and product observations. `xtask/tests/semantic_evidence_inventory.rs` checks
their separate roles in the inventory.

Tests live in `xtask/src/reports/verdict_corpus_tests.rs`:

- `check_affected_classification_matrix` maps fixture and process-runner
  changes to every corpus and checks ordinary language-specific paths.
- `check_affected_selection_and_output_lines` covers combined selections and
  the disclosure of unrun languages.

- `score_follows_the_truth_table_in_both_error_directions`
- `finding_verdict_mirrors_triage_classes_and_named_limits`
- `anchored_findings_keep_only_candidate_current_findings_on_the_anchor`
- `declared_binding_reads_only_a_let_declaration`
- `anchored_findings_follow_a_retarget_only_for_the_anchor_binding`
- `case_verdict_ranks_gap_over_credit_over_limit`
- `contradictions_flag_each_internal_inconsistency_and_pass_a_clean_finding`
- `summary_contradictions_compare_counts_with_the_findings_list`
- `summary_contradictions_account_for_suppressed_findings`
- `ratio_text_is_fixed_precision_and_names_an_empty_denominator`
- `apply_patch_rewrites_the_anchored_line_and_reports_it_as_added`
- `apply_patch_refuses_drifted_context`
- `parse_patch_refuses_renames_and_empty_input`
- `parse_patch_holds_hunks_to_their_declared_counts_and_starts`
- `relativize_probe_files_strips_only_the_run_root`
- `committed_corpus_is_valid_and_measures_both_error_directions`
- `validator_rejects_a_label_that_contradicts_its_mutant_outcomes`
- `validator_rejects_an_expected_verdict_outside_the_truth_table`
- `validator_rejects_a_retained_file_whose_digest_moved`
- `validator_rejects_an_anchor_the_diff_does_not_add`
- `validator_rejects_ids_that_are_not_one_safe_path_segment`
- `validator_rejects_a_diff_that_patches_an_unretained_path`
- `validator_requires_both_truth_directions`
- `expected_report_rows_agree_with_corpus_labels`
- `build_report_counts_rates_over_the_right_denominators`
- `corpus_records_load_in_file_name_order_and_must_match_their_ids`
- `in_file_name_order_sorts_a_shuffled_listing`
- `split_moves_the_one_file_layout_into_records_without_loss`
- `drift_names_moved_missing_and_stale_rows_and_a_subset_compares_only_its_rows`
- `summary_derived_from_blessed_rows_equals_the_run_summary`
- `expected_report_rejects_rows_that_change_scoring_definition`
- `opted_in_rows_distinguish_named_limits_and_missing_discriminators`
- `reach_evidence_keeps_each_state_with_its_claim_and_count`
- `validator_rejects_a_case_that_borrows_another_cases_diff`
- `check_all_finds_every_language_corpus_and_refuses_one_without_a_header`
- `contradiction_counts_use_one_per_finding_unit`
- `stored_paths_keep_vendored_rust_out_of_the_workspace`
- `validator_holds_each_subject_origin_to_its_own_provenance`
- `report_keeps_authored_rates_apart_from_upstream_rates`
- `validator_requires_a_replayable_mutated_line_that_changes_the_anchor`
- `validator_refuses_a_mutated_line_on_a_behavior_change`
- `validator_refuses_a_test_command_the_replay_cannot_run`

The derived rates' consumers are tested beside them:
`verdict_corpus_sources_derive_each_rate_from_the_committed_rows` and
`spec_example_coverage_resolves_from_the_committed_fixtures` in
`xtask/src/reports/dx_scoreboard/tests.rs` and
`verdict_receipt_derives_the_summary_from_rows_in_file_name_order` in
`xtask/src/public_proof.rs`. The same consumer's
`verdict_receipt_rejects_a_row_that_hides_a_false_verdict` rejects a false
outcome relabeled as ideal while its independently loaded case stays unchanged.
`only_a_run_names_the_analyzer_build`,
`run_analyzer_version_names_every_distinct_build` and the ignored live
`run_corpus_names_the_build_that_ran_it` in
`xtask/src/reports/verdict_corpus_tests.rs` pin the run identity, and
`verdict_section_names_what_ties_the_rows_to_a_build` in
`xtask/src/public_proof.rs` pins the page statement.

Public proof display regressions in `xtask/src/public_proof.rs`:

- `verdict_percentages_round_counts_once` checks exact-count rounding in the
  verdict table and shortfall prose.
- `verdict_percentage_uses_canonical_half_up_ties` checks an exact halfway value.
- `verdict_zero_denominator_preserves_existing_receipt_behavior` checks the
  existing rejection of the canonical empty marker and the legacy display
  for a numeric zero-denominator receipt.

Relabel tests live in `xtask/src/reports/verdict_corpus_relabel_tests.rs`:

- `parse_args_defaults_and_rejects_conflicts`
- `sample_order_is_deterministic_per_seed_and_rotates_across_seeds`
- `test_command_args_accepts_only_plain_cargo_test`
- `classify_run_separates_test_failures_from_build_failures`
- `names_failing_test_accepts_module_qualified_forms_only`
- `apply_mutated_line_keeps_indent_and_line_numbers`
- `mutant_drift_names_each_way_a_label_can_be_wrong`
- `observed_truth_follows_the_corpus_rule`
- `toolchain_release_ignores_the_host_triple`
- `declares_workspace_reads_only_a_workspace_table`
- `labeled_toolchain_names_the_rustup_release`
- `link_stays_inside_refuses_links_that_leave_the_copy`
- `copy_checkout_refuses_a_chain_of_links_that_resolves_outside`
- `relabel_receipt_records_git_head_and_corpus_digest`
- `corpus_digest_refuses_non_utf8_names_instead_of_colliding_on_replacement`
- `corpus_digest_keeps_backslash_names_distinct_from_nested_paths`

Spec-example coverage tests live in
`xtask/src/reports/verdict_corpus_coverage_tests.rs`:

- `numbered_examples_read_only_top_level_items_under_acceptance_examples`
- `numbered_examples_skip_tilde_and_long_fences_until_a_matching_close`
- `spec_ids_come_from_the_spec_file_name`
- `example_ids_accept_only_the_canonical_spelling`
- `citations_of_malformed_unknown_or_unnumbered_examples_are_rejected`
- `citing_an_out_of_scope_spec_is_rejected`
- `an_example_both_waived_and_covered_is_rejected`
- `ledger_must_name_every_spec_with_numbered_examples_and_only_real_ones`
- `coverage_counts_cited_in_scope_examples_over_the_unwaived_ones`
- `lock_gate_fails_on_a_lost_example_and_invites_a_line_for_a_new_one`
- `lock_files_parse_sorted_unique_entries_and_reject_the_rest`
- `committed_ledger_is_valid_and_locks_every_covered_example`
- `spec_example_coverage_for_a_tempdir_does_not_scan_the_repo_specs`
- `spec_example_coverage_for_corpus_fails_when_the_ledger_omits_a_numbered_spec`
- `spec_example_coverage_for_corpus_fails_when_a_citing_case_names_no_subject`

Oracle-accuracy tests live in
`xtask/src/reports/verdict_corpus_oracle_tests.rs`:

- `classify_names_each_of_the_five_outcomes`
- `strength_ranks_smoke_below_weak_below_medium_below_strong`
- `the_claim_is_the_strongest_entry_and_prefers_the_expected_kind_on_a_tie`
- `observed_oracles_read_the_labeled_test_across_every_anchored_finding`
- `validation_rejects_unknown_kinds_strengths_and_malformed_labels`
- `ledger_needs_a_gate_within_the_labeled_count_and_real_spec_examples`
- `gate_fails_below_the_floor_or_above_the_ceiling_and_invites_tightening`
- `oracle_scores_stay_out_of_the_verdict_rates`
- `committed_labels_are_valid_and_the_expected_report_meets_the_gate`
- `the_gate_arms_only_for_a_whole_corpus_run_with_an_oracle_table`
- `a_corpus_without_a_ledger_refuses_oracle_labels`
- `a_label_that_could_be_elided_or_names_two_tests_is_refused`
- `the_coverage_board_refuses_labels_without_an_oracle_table`

## Implementation Mapping

- `xtask/src/reports/verdict_corpus_records.rs` loads the physical records
  using the strict parser in `xtask/src/corpus_identity.rs`.
- `xtask/src/reports/verdict_corpus.rs` owns validation, materialization,
  scoring, and rendering.
- `xtask/src/reports/verdict_corpus_coverage.rs` owns the numbered-example
  reader, the spec-coverage ledger and citation law, the coverage metric,
  and the floor gate.
- `fixtures/rust-verdict-corpus/spec-coverage.toml` is the ledger.
- `xtask/src/reports/verdict_corpus_relabel.rs` owns replaying runtime
  truth.
- `xtask/src/reports/verdict_corpus_oracle.rs` owns `expected_oracle`
  label law, the observed-oracle read, outcome classification, the
  `oracle_accuracy` section and the oracle gate.
- `fixtures/rust-verdict-corpus/spec-coverage.toml` is the ledger,
  including the `[oracle]` gate table and the `[grid]` gate table.
- `xtask/src/reports/verdict_corpus_grid.rs` owns the operator grid, the
  trap table and the grid gate.
- `fixtures/rust-verdict-corpus/` holds the corpus, retained upstream and
  authored subjects, case diffs, and the expected report.

## Metrics

- `verdict_corpus_false_verdict_rate`
- `verdict_corpus_false_actionable_rate`
- `verdict_corpus_contradiction_rate`
- `verdict_corpus_avoidable_abstention_rate` (dx-scoreboard
  `trust.verdict_corpus_avoidable_abstention`, target 0.28, lower is better);
  the total `verdict_corpus_abstention_rate` stays reported
  (`trust.verdict_corpus_abstention`, target 0.32)
- `verdict_corpus_spec_example_coverage` (dx-scoreboard
  `trust.verdict_corpus_spec_example_coverage`, target 1.0, regression
  margin 0)
- `verdict_corpus_oracle_accuracy` (dx-scoreboard
  `trust.verdict_corpus_oracle_accuracy`, target 1.0, higher is better)
- `verdict_corpus_oracle_overclaim_rate` (dx-scoreboard
  `trust.verdict_corpus_oracle_overclaim_rate`, target 0, lower is better)
