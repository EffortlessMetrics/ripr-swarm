# RIPR-SPEC-0122: Bounded Human Check Output

Status: accepted

Owner: product / swarm

Created: 2026-07-07

Linked proposal:

- None yet

Linked ADRs:

- None yet

Linked plan:

- None yet

Linked issues:

- [#2273](https://github.com/EffortlessMetrics/ripr-swarm/issues/2273) -
  digest discriminator label and `preview_limited` safe-next-action wording
  must reflect discriminator state and repair-packet completeness.
- [#8165](https://github.com/EffortlessMetrics/ripr-swarm/issues/8165) -
  the bounded default verdict uses plain language only; schema tokens stay
  in `human-full`, JSON, and `explain`.
- [#10691](https://github.com/EffortlessMetrics/ripr-swarm/issues/10691) -
  the default view and `human-full` drop internal nouns (probe, canonical gap,
  observable sink): plain Summary words, `Gap ID (for scripts)`,
  `Missing check`, plain static-limited wording; `human-full` keeps the stable
  tokens glossed.
- [#9346](https://github.com/EffortlessMetrics/ripr-swarm/issues/9346) -
  Start-here selection ranks changed-file role first, so an unknown probe
  seeded by a test-file edit cannot lead over a decisive production
  verdict.
- [#9373](https://github.com/EffortlessMetrics/ripr-swarm/issues/9373) -
  item 1 explains the bounded Evidence stages and conservative state words
  beside the selected finding; items 2 and 3 name the unknown stage on each
  `Hidden:` row (`unknown: infection unclear`, `unknown: propagation unclear`,
  `unknown: static analysis limited`) and gloss each listed class once under
  `Hidden classes:`. The `weak` and `unrevealed` glosses describe a test link
  without assuming that the test reaches a particular listed finding (#16456).
  The shared `ExposureClass::plain_label` is unchanged.

- [#10716](https://github.com/EffortlessMetrics/ripr-swarm/issues/10716) -
  non-Rust stub paths receive a typed capability refusal and a manual-test
  route before Rust analysis; also covers the language-refusal subset of #10708.

Linked PRs:

- [#1489](https://github.com/EffortlessMetrics/ripr-swarm/pull/1489) -
  bounds default human output, preserves exhaustive output as `human-full`,
  warns on repo-scoped formats with diff-bounding flags, and clarifies
  `first-pr --check` missing-packet recovery.

Support-tier impact:

- No tier change. This spec changes the default terminal presentation for
  `ripr check --format human`; it does not change analyzer classification,
  pass/fail authority, check JSON schema, SARIF, GitHub annotations, badge output, or
  repo-exposure evidence.
- Support-tier definitions remain governed by
  [docs/status/SUPPORT_TIERS.md](../status/SUPPORT_TIERS.md).
- Human output remains static advisory evidence. It must not claim runtime
  mutation confirmation, test adequacy, or exhaustive correctness.

Policy impact:

- Register this spec in `policy/doc-artifacts.toml`.
- No new crates, binaries, dependencies, parsers, runtime executors, or LSP
  servers introduced by this spec.

## Problem

`ripr check --format human` previously rendered every finding as a full evidence
section. On large diffs, this turned the default terminal surface into an
evidence dump instead of a repair triage view. The default human surface should
answer "what do I inspect first?" while raw evidence remains available through
an explicit full format or JSON.

Repo-scoped formats also surprise users when combined with `--base` or `--diff`:
those flags do not bound formats such as `repo-exposure-json`, `repo-sarif`, or
`agent-seam-packets-json`.

## Behavior

### Default human output

`ripr check --format human` and the `text` alias render a bounded start-here
view:

```text
Header
Summary counts
Start here:
  State: <plain words>
  One selected finding or safe next action
Hidden:                                    (only when N > 0)
  N lower-priority finding(s) omitted from default human output [(language identity)].
  More: rerun with --format human-full (full evidence) or --format json (machine data)
```

When the run analyzed `--base HEAD~1` (including the bare check's last-commit
fallback, #13644), each `rerun with` hint reads
`--base HEAD~1 --format <format>`, so the rerun reads the same commit (#20454).

The Summary prints a number only when it says something the rest of the
header does not (#20589):

- A class bucket is named only when it is non-zero. The named buckets count
  the behaviors that are neither suppressed nor withheld by an owner opt-out,
  so an unnamed bucket is zero.
- The found count and the count the reader's suppression policy removed
  (`N found, M suppressed by your settings`) print when something is
  suppressed or when the found count differs from the behavior count. When
  every checked behavior is one listed finding and nothing is suppressed, the
  clause is left out.

The word is never "shown" and never "hidden", because the bounded digest
renders exactly one finding and the `Hidden:` block below names the rest
(#10691). When several checks share one edited line (a predicate and a return
value on the same line), the Summary names the candidate line count (`2
changed behaviors checked on 1 candidate line`) so the number matches the edit
(#15313). When every finding reads as noticed and `State:` says `no test gap
found`, the Summary ends with `No test gap` (followed by `: N listed, M
suppressed by your settings` when those counts print) instead of `N found`, so
the two lines never disagree (#15313).

When the selected line leaves a round or square bracket open and the next
changed lines have findings of their own, `Changed behavior` prints the whole
statement on one line with its range (`Changed behavior (lines 87-91): if (
isinstance(src, Set) and chain ):`). The text holds only lines ripr analyzed;
a statement whose next line has no finding ends with `…`. Only Python,
TypeScript and JavaScript lines are joined, and only when the brackets of every
line can be counted: a comment, a regular expression, a template, a prefixed
or triple-quoted string, an unclosed quote, or a line with `{` or `;` that
leaves a bracket open keeps the first line as it is (#21212).

When the action line of a TypeScript or JavaScript finding says ripr cannot
tell whether the test at one location covers the change, `Related test` shows
the row that holds that location, so both lines name one test. A finding that
shows no related test still shows none (#21212).

When ripr could not confirm that the related test's assertion observes the
change (`observation_unconfirmed`), the next line says how to settle it: `To
settle it: run that test, undo only this change and run it again; if only the
second run fails its assertion, the test already covers the change`. No other
miss prints it (#21212).

The `Counts:` line gives the size of the diff ripr read: `Counts: 1 changed
file, 2 changed lines`. It adds `, N candidate lines` when no behavior was
checked or when there are more candidate lines than behaviors. The behavior
and finding counts stand in the Summary. `human-full` keeps the
`N of M finding(s) unsuppressed` form with the stable class tokens, each
glossed once on a `Terms:` line beneath the Summary.

Human lines use plain words only (#8165): the default surface carries no
snake_case schema token and no parenthesized stable id, so a reader never
needs the internal vocabulary: `State: a test gap to inspect or repair`,
`Analysis outcome: findings below (analysis complete)`, the digest line
`Static exposure: weak (severity: warning, confidence 0.92)`, the `Hidden:`
bullets' plain class words, and a summary that names classes in plain words
(`Summary: 4 changed behaviors checked: 2 partly noticed, 1 reached but not
noticed, 1 no test path`; with zero changed behaviors, `Summary: 0 changed behaviors checked`, never
"nothing to check", because a skipped language makes the run incomplete). The three unknown classes share the one plain word `unclear` and sum
into a single bucket. "Partly noticed" and "reached
but not noticed" both say a test gets to the change, so when a finding in
either bucket has a reach stage that is not `yes` (or callee-only reach), the
bucket says how many and what that means for the bucket's word: `2 partly
noticed (1 only through a test link ripr could not confirm, so no test is known
to notice it)`, and `... so no test is known to reach it` for "reached but not
noticed" (#18346). The count uses the same rule as the per-finding reason `test reach
to this change is not established`, so the Summary and the finding under it
cannot disagree (#15295); a bucket with no such finding is unchanged. A
finding withheld by a suppression policy or an owner opt-out has left its
bucket and is not counted in the note either.
A file name that holds a line break, carriage return or tab is spelled with
`\n`, `\r` or `\t` wherever a limitation line, its recovery text or a path
listing names it, so the name stays on that one line and its tail can never
print as a line of its own (#16455). Structured path fields keep the raw name.
The same holds wherever a finding, repair or pilot report quotes a path or a
test title (#17514): the printed line stays one row. The fragment that prints a
finding's location, owner, related test, test title or source-value row spells
it there, so a title changes no row but its own. An evidence entry that quotes
multi-line source keeps its lines. A Python preview repair card spells the
file names its fields quote, on the `check`, `explain` and `pilot` reports and
in the written pilot summary. The TypeScript preview card does so for its
owner, changed-behavior and related-test rows, and the TypeScript raw-evidence
and limitation rows and the safe next action that quotes a limitation spell
the file name or import specifier they quote. These rows are covered also when
nothing precedes a name's first line break, as are the Python reason for a
module-level change and the `pilot` lists of Rust files that do not parse or
were declined. Where a Python preview verify command in `pilot`, or a
TypeScript preview card's verify command, would hold a line break or other
control character, no command is printed and the report says there is no
verified command; a command that spells such a character as a shell escape is
printed. JSON
documents keep the raw value. The `check` notices on standard
error do the same for each name they list: the `--verbose` verdict and file
listing, the deleted-file sentence and the changed-elsewhere sentence. A control
character or line separator from a path is percent-encoded inside finding and
gap ids (`%0A`), in every format, and a printed shell argument spells a line
break or tab as an escape, so each command is one line.

The prose that `repair`, `continue`, `status` and the agent card print, and
every refusal message, passes one more step: each work-tree file name that holds a line break is respelled
where the finished text quotes it. That step is narrow and bounded. A name
changes only where it stands between delimiters, has text before its first
break, and ends in a file extension. Git must list the work tree within 20
seconds and 16 MiB, and the comparison work has a fixed budget; past a bound,
the prose is printed as its fragments composed it and names not yet read keep
their spelling. The time and memory of the step grow with the text and the
listing, not with their product.

Not covered: a line break in the `--root` directory name itself; U+2028, U+2029
or NEL in paths quoted by repair refusals and other prose outside the
terminal-escaped reports; and, in that prose, a name without an extension or
with only whitespace before its break that no fragment spells. A file name that
meets the conditions of the step can still join two rows where its exact
spelling coincides with ripr's own text between the same delimiters; it cannot
add text.
Limitation lines on this
surface likewise drop their parenthesized kind/stage and recovery tokens; a
`language_adapter_unavailable` limitation renders as one `Not analyzed:` pointer
to the preview-language note, which carries the `ripr.toml` recovery block
(#10691). The pointer is printed only when such a note follows for that
limitation: with no preview-language advisory, or for Rust switched off in
`[languages]` (which has no such note), the line drops the pointer and a
`Fix:` line carries the limitation's own recovery (#14152). When the
pointer names languages that are off, one line names each of them
(`1 changed TypeScript file and 1 changed Python file`), and with more than one
off language a single `[languages] enabled = [...]` block after all notes
enables every one of them (#15288). The list replaces project detection, so it
also names every language already on for the root, whether or not the diff
touches it; the `ripr repair` message for a language that is off does the same
(#22768). A limitation from an enabled adapter
whose run was unavailable or invalid keeps its own pointer line. `Limitation:` lines that name
a file print above those that only count items across the project (#20297).
The static-limited `State:` line reads `ripr cannot tell from reading
the code whether tests would notice this` (for a missing path without a named
limit see #21212 below), and the internal noun "observable
sink" never appears (`something a test can check (a return value or side
effect)`). A Python, TypeScript or JavaScript finding of an unknown class
(`static_unknown`, `infection_unknown` or `propagation_unknown`) gets the same
line with ` (preview language, advisory only)` behind it (#21212); every other
preview finding reads `preview language, advisory only`. The state id stays
`preview_limited`. The canonical gap id is labelled `Gap ID (for scripts)`; because the id
embeds a slug of the changed expression, the human and GitHub renderings cap
it at 240 characters and end a cut id with `… (truncated; full id in --format
json)` (display only, #13660: JSON and agent output keep the full id, and a
truncated id does not resolve in `ripr repair`). The
bounded digest's drill-in commands and the repair start carry the same kind
of consumer label (#12431): a `  (finding id, for explain/context)` line sits
above the `ripr explain` / `ripr context --at` pair, and a
`  (spot id, for repair)` line sits above a printed `ripr repair <seam-id>`
start, naming the distinct id domain each selector keys on in plain
glossary-safe words. The label is its own line, never part of the command, so
every printed command stays byte-identical (line-copy and downstream line
parsing keep working, and the TypeScript gap-bound start needs no label: its
`--gap-id` flag already names its domain). `human-full`'s per-finding
`Drill in:` block prints the same finding-id label through the same shared
renderer. The promise covers renderer-controlled labels on the
bounded surface; producer prose (for example a next-step sentence), file
paths, and required CLI or probe identifiers are data, not renderer labels,
and are unchanged. The schema ids and their meanings are unchanged and stay
available on the retention surfaces: `--format human-full` keeps the header,
digest, limitation, and outcome schema forms it already rendered (the
bounded-only triage sentence was never part of that surface), JSON is
unchanged, and `ripr explain` keeps the exact schema tokens.

`ripr explain`'s Evidence window skips a function-argument source-value row
when a missing-discriminator reason already lists the same name and value in
its `observed <name> values:` segment, since the Weakness line right below
prints that fact (#15421). The skip applies only while the source-value window
is untruncated, so a `showing N of M` row stays true, and a skipped row still
counts as an added row, so the literal evidence fallback stays off.
`human-full`, JSON and agent output keep every row.

The trailing block is state-dependent, because a `Hidden:` heading over a
literal `0 lower-priority finding(s) omitted` line claims a suppressed
remainder that does not exist:

- `N > 0` — the heading is `Hidden:` and the count line is rendered. The
  omission is the reason the section exists. When any omitted finding carries
  preview `language_status` or a non-Rust `language`, the count line appends
  a parenthetical identity breakdown from those fields (`Python preview: 1`).
  Unlabeled preview remainder uses `preview-language: N` rather than inventing
  a language name. Rust-only remainder stays the count line with no breakdown.
  This reads finding identity already on the omitted records; it is not the
  language-availability projection owned by #2615.
- The omitted set's currentness mix is named wherever it is not purely
  lower-priority candidates, whether or not a top gap was selected (#5021).
  Base-side evidence (`base_deleted`, `moved_or_renamed`) and
  `unresolved_subject` findings are not candidate edit targets, so when they
  share the omitted set with lower-ranked candidates the count line states the
  total first and then the mix — `T finding(s) omitted: L lower-priority, B
  base-side evidence (not candidate edit targets)` (a `U unresolved
  currentness` clause joins when present), so the leading count always
  equals the number of findings the listed bullets represent (#8389) — and an omitted set that is entirely
  base-side or entirely unresolved currentness says so (`All N omitted
  finding(s) are base-side evidence, not candidate edit targets.`). Pure
  lower-priority omitted sets keep the single count clause. In a mixed set,
  each row that is not a lower-priority candidate names its category after its
  class (`(weak, base-side)`); a candidate row carries no label (#20589).
- A removed-code-only run whose `Removed code` block names every removed line
  prints the count line here without rows and without `Hidden classes:`,
  because the rows would list the same lines again (#20589). When that block
  names only the first three lines, the rows and the class glosses print.
- When any omitted finding is on current code, the block is compact (#21212).
  The other possible gaps (`weak`, `unrevealed` or `no path` on current code)
  print one row per file and class, with every line and no kind or reason:
  `./src/set.rs:972, 999, 1001 (weak)`. Past 12 separate runs of lines, a row
  gives their span and count instead. At most five rows print, best first in
  the shared check-JSON priority order. Below the rows, one line says that the
  `explain` command above, with `FILE:LINE` in place of the finding id, gives
  the reason behind a row. When another finding shares that line, the row
  stands alone and ends with `id: <finding id>`, so `explain` with that id
  works in one step (#22376). The line repeats no flag, so the analyzed range
  cannot be lost. The `Not listed:` line then counts
  everything else by kind: possible gaps past the fifth row, changes ripr
  could not judge, changes the tests appear to notice, old code, and changes
  ripr could not tie to current code. Every finding in the count line
  is on a row or in this line; findings that share a line and class print that
  line once. A finding whose row carries a `Test id` keeps that
  row, and an omitted set with nothing on current code keeps the rows described
  below. `human-full`, JSON and SARIF keep every finding.
- The remainder line (`… and N more omitted finding(s): …`) stands directly
  under the rows it continues, above the shared stub command and `Hidden
  classes:`.
- Byte-identical hidden rows (same location, class, kind, reason, test note
  and any stub sub-block) collapse into one bullet ending ` (xN)`, where `N` is the
  number of findings it stands for (#8389), and same-owner rows group as
  described below (#14299). The count line and the `… and N more`
  continuation keep counting findings, not bullets, so no finding disappears
  from the totals; the twenty-row listing cap counts rows.
- `N == 0` — there is no heading and no count line. The `More:` line still
  renders, because the two other views remain useful when nothing was omitted.

The `More:` line has the same words in both states: under `Hidden:` it is
indented as part of the block, and otherwise it stands alone.

The block ends with one blank line. A trailing `Note:` after it (an empty
range caveat, a working-tree or preview-language disclosure) opens directly
after that blank line, so exactly one blank line separates them; a report
with no trailing note keeps its final blank line (#14318).
`--format human-full` follows the same rule: its last finding block ends
with one blank line, and a trailing `Note:` opens directly after it.

A `Hidden:` row prints its reason whole, on one line, with whitespace
collapsed (#20248). One exception keeps the report bounded: a reason longer
than 900 characters, which only a very long quoted source expression produces,
prints its first and last 400 characters around
`… (<N> characters left out) …`, so the claim and the hedge at its end still
print. The reason is the one the row
already named (the static limitation, else the first missing entry, else the
class's stage summary); the row writes no reason of its own.

A gap row may add one note after the reason. A gap row is a `weak`,
`unrevealed` or `no path` finding that is current on the candidate side, has no
static limitation, has no untraced reach witness and whose digest would not
call its missing entry an `Analyzer limit`. No other row takes a note. A note
follows the reason without the reason's final period:

```text
- src/lib.rs:10 (weak); kind: predicate; reason: <reason>; test file: tests/label.rs
- src/lib.rs:21 (no path); kind: predicate; reason: <reason>; test file: tests/label.rs (no call path found)
```

The test file is the producer's suggested test file, else the related test the
digest would name. It is noted only when the selected finding names it neither
as its related test nor as its suggested test file. A `no path` row reads
`test file: <file> (no call path found)`; a `weak` or `unrevealed` row
whose reach is not established reads
`test file: <file> (test reach not confirmed)`.

A gap row with no test ripr can name takes no note.

Rows group (#14299) on the whole text after `kind:`, so rows whose reasons or
notes differ stay apart. `same as above` stands for the reason alone; the row
keeps its own note.

Hidden finding locations use the same shared location renderer as selected
and full findings: paths under the analysis root carry `./` and a
workspace-relative path. Outside-root paths, parent-traversal remainders and
unrooted relative paths retain the shared renderer's fallback spelling and
encoding. This presentation rule also applies when no finding is selected;
it does not re-coordinate base-side findings or change their currentness.
A hidden finding that carries `base_line` (a finding on a removed line,
RIPR-SPEC-0151) names that old-file line as `./path (old line N)`, the same
wording as the `Removed code` rows, instead of `./path:N` with the head
anchor, and it is never folded into a grouped multi-line row; rows for
different old lines therefore stay separate (#17421). A finding without
`base_line` keeps `./path:N`. When the diff renamed the file, the row reads
``(old line N of `old/path`)`` from `base_file` (#18014).

From a directory below the analysis root, human `File:`, arm-head, condition-only,
owner opt-out, suppression and triage rows give the path from the invocation
directory. For example, from `py/`, both an absolute root and `--root ..`
show `../src/price%tax.rs:2` for the file named `price%tax.rs`. A literal
percent stays literal in these rows. Non-UTF-8 bytes keep their escapes.
At the root, and for files outside it, the shared spelling still applies
(#15473, #15566).

The finding header and JSON keep the encoded finding location
(`./src/price%25tax.rs` in this example). In `--format agent`, read an
in-root gap location and its `tN=` test path from the analysis root. Gap
rows omit JSON's leading `./` and retain its percent encoding, so this gap
reads `src/price%25tax.rs:2` from either directory. Selector identities,
test references and gap folding keep their existing keys.

When the hidden identity list exceeds its 20-row window, its remainder
line tells readers to set `RIPR_CHECK_FINDINGS_BYTES=0` for all JSON IDs.
The `More:` line supplies the `--format json` flag once.
Default check JSON has its own findings-array byte budget; the explicit
opt-out recovers the full finding set without changing either display cap.
When that JSON budget engages, it keeps the highest-priority findings
(candidate-current first, then the strongest gap classes) rather than a
file-order prefix, and its `limited_findings_bound` message names the dropped
counts per class and file (#10093).

The hidden identity list chooses its 20 rows by that same priority order when
the omitted findings need more than 20 rows, so a gap in a late-sorting file is
named ahead of an already-noticed finding in an early one. The chosen rows
still print in report (file, line) order, and the remainder line counts the
findings outside the window by class, for example `… and 7 more omitted
finding(s): 7 exposed. For all JSON IDs, set RIPR_CHECK_FINDINGS_BYTES=0.` At 20 or
fewer rows every row is listed (#14233). The hidden test-stub rows use a separate report-order cutoff: they
take the first 20 omitted findings in report order and keep the ones that offer
a stub route, so a routed stub row can fall outside the displayed `Hidden:`
window and a row inside that window can have no stub route (#14687).

Omitted findings that share file, owner, class, currentness label, reason
and test note (findings with no resolved owner never group)
print as one row that names the members' lines, the count, the owner and the
kinds. The lines print as their consecutive runs (`3, 5` or `10-12, 15`)
when there are at most three runs, so such a row never names a line that no
member is on. More runs print the covering span with the count of distinct
member lines inside it, not the span length (`1078-1241 (5 distinct lines)`
means 5 member lines somewhere in the 164-line span); that fallback row can
name lines between members that no member is on (#14682). The fallback shape is
pinned end to end by `fixtures/hidden_row_span_fallback`. For example:

```text
- src/lib.rs:1078-1241 (5 distinct lines) (weak); 7 changed behaviors in `parse_headers_iter_uninit`; kinds: field_construction, call_deletion; reason: …
```

Members that share line and kind keep the single
row with its `(xN)` repeat count. A finding that offers its own test stub
keeps its own row. The 20-row window then bounds rows, not findings: beyond
20 rows it keeps the rows whose best member ranks highest in the priority
order above, printed in the order of each row's first finding, and the
remainder line counts the findings in the rows it left out (#14299).

A row whose reason is longer than 40 bytes and equal to the reason of the row
printed just above it prints `reason: same as above` instead of repeating the
sentence, so a run of rows that differ only by file or kind states a shared
limitation once (#14308). Shorter reasons print on every row. `human-full` and
machine formats keep every reason.

The canonical next action's two `considered finding` alternates are chosen by
the same priority order from the findings `Start here` did not select, so a
gap is offered before an already-noticed finding that sorts earlier in the
report; findings of equal priority keep report order (#14266).

When a selected finding exists, the digest includes file and line, static
exposure class, changed behavior, first missing discriminator when known,
related test when known, suggested repair or verify command when known, and a
short evidence summary.

The evidence summary leads with one compact line naming all five stage states,
because evidence ordering is pipeline-ordered (reach, infection, propagation,
observation, discriminator) and a purely positional detail window hides the
decisive stages behind a remainder count (#4324):

```text
  Evidence: reach yes · infection weak · propagation yes · observation yes · assertion missing
    Terms: rerun with `--legend` for the stage, state and summary definitions
```

The digest keeps that one `Terms:` pointer beside the compact line on runs that
print no legend block, so the finding, its missing evidence and its next step
stay adjacent. On a first run (and on `--legend`) the full legend prints once,
under an `Evidence terms:` heading (#10481), and the `Terms:` pointer is
omitted: telling the reader to rerun with `--legend` beside the legend the same
output already shows is a doubled, circular line (#17342). The block closes the
report header, above `Start here:`, so the last rows of the report are the
finding's own routes (`Next:` drill-down and any repair or stub start) and an
80x24 terminal ends on the next action, not on the glossary (#17835):

```text
  Evidence terms:
    Stages (static evidence): reach = test path to changed owner; infection = inputs can activate change;
      propagation = changed effect reaches output; observation = related test/assertion evidence;
      assertion = a test assertion tells intended from wrong behavior
    States: yes = evidence found; weak = partial evidence; no = evidence not found; unknown/opaque = analysis limited;
      missing = a needed test input or assertion is absent; not established = assertion unconfirmed; not applicable = stage unused
    Summary terms: changed behavior = one change point ripr checked; appear noticed by tests = a test appears to notice the change;
      partly noticed = tests appear to notice it only partly; reached but not noticed = linked to a test, but nothing appears to notice;
      both can rest on a test link ripr could not confirm; the reach stage says which;
      no test path = no test path found; unclear = analysis limited, not a verdict;
      found = listed for review; suppressed by your settings = hidden by your suppression policy;
      base-side = evidence from the old code, not an edit target; candidate line = changed line ripr considers
```

The legend prints once for the selected digest, including an exposed finding when
selected. It explains static evidence,
not execution or test adequacy. `weak` means partial evidence across the stages,
and `no` means evidence was not found, never that a behavior is impossible.
The `Summary terms` lines define the words the `Summary:` count line prints
(changed behavior, appear noticed by tests, partly noticed, reached but not noticed,
no test path) in the same static vocabulary (#9244 item 4); its last lines also define
`found`, `suppressed by your settings`, the `unclear` bucket, `base-side`
and the Counts line's `candidate line` (#9244 item 4 leftovers, #10691). They claim no runtime mutation outcome.
The CLI prints the legend block on the first standalone human run in a build tree that
selects a digest (a `--output-dir` fanout member always carries it and does not
count) and records that in `target/ripr/legend-seen` only when the block actually
rendered; later runs omit the block and keep only the `Terms:` pointer to
`--legend`, which prints it again. Library
callers and an unwritable output tree always get the full legend (#10481).
No legend block renders when there is no selected digest (empty, all-suppressed,
base-side-only, or unresolved-currentness-only findings). The block adds a fixed
twelve lines (the `Evidence terms:` heading and eleven legend lines) above
`Start here:` and replaces the one `Terms:` pointer line, so a first run is eleven lines
longer than a later run; it does not expand the per-stage detail window. Full human and
machine formats retain their existing contracts. This addresses item 1 and #9244
item 4 only; the shared class vocabulary and per-class discoverability in items 2
and 3 are unchanged.

Stages summarize independent static signals. Observation can reflect a
matching assertion, an extracted test check, or a preview adapter's related-test
evidence. An observation `yes` alone establishes neither changed-arm execution
nor observation of its changed effect; consult the infection and discriminator
evidence.

Every stage always carries an evidence line, so the compact line names all
five stages for every finding and never silently drops one. The `missing` state
covers absent inputs and absent assertions, such as an exact error
variant assertion when the test already supplies the relevant input.

The fifth stage is labelled `assertion` in the default digest and its legend
(#10692; the internal stage name `discriminate` and the word "discriminator"
stay in JSON, SARIF, the editor and `--format human-full`). The assertion token
keeps the full evidence line's semantic: the
`discriminate` stage grades the strongest related oracle, so on a non-`exposed`
finding a `yes` grade
renders as `missing` (a named missing discriminator exists) or
`not established` rather than claiming a discriminator the digest
simultaneously reports missing. The per-stage prose detail stays in the
bounded window beneath it: the first two detail lines render verbatim, and
when detail remains the line
`- N more detail line(s) in --format human-full` discloses the count and names
the recovery format. `--format human-full` still renders every evidence line,
and no machine format reads the compact line.

An `unrevealed` finding whose reach is proximity-only weak (every related
test shares only the changed file or a name token, and none is seen calling the
owner) renders `Why unrevealed: no test is confirmed to reach this change;
related tests are linked only by a shared file or name` (#15336). The wording
is chosen only when the reach summary carries the producer's proximity-only
marker; any other non-`yes` reach keeps `test reach to this change is not
established`, and callee-only reach keeps its own hint.

The same unsupported-reach rule (#15295) also sets the finding's human
severity and the `State:` words (#15336). Such a finding is a possible gap,
not a confirmed one: the digest, the full render and the `ripr explain`
render show a configured `warning` for it as `note` (a configured `off`,
`info` or `note` is kept), and when it is the selected top gap the
digest's `State:` line reads `a possible test gap (test reach not confirmed)`. The `top_gap` state id and the next action are
unchanged. When the selected finding is a Rust `no_static_path` line without a
named limit, the line reads `a possible test gap (no test path found)` instead
of "ripr cannot tell" (#21212). Three cases keep other words: a function nothing
in the workspace calls (`a test gap to inspect or repair`), a workspace without
Rust tests, and a run that could not read some Rust tests (a changed Rust file it
failed on, or an unchanged test file it indexed lexically), which keeps "ripr
cannot tell". The class is unchanged. The state id stays `static_limited` when
such a line is the only candidate, and `top_gap` when it leads ahead of a gap
that would otherwise be selected. The first-run Evidence legend, explicit `--legend` and the
`--format human-full` `Terms:` line describe both reached buckets as linked
to a test, and say both can rest on a test link ripr could not confirm, with
the reach stage saying which. Class, counts, JSON, SARIF, GitHub annotations,
LSP diagnostics, `missed.txt` and gate decisions are unchanged.

A TypeScript `weakly_exposed` finding whose related tests already hold a strong
oracle the analyzer cannot tie to the changed line is also a possible gap
(#19531). The producer marks exactly two readings with the evidence fact
`untied_strong_oracle: line_shape_unrecognised` or `untied_strong_oracle:
boundary_unwitnessed`, only when the finding's missing line is still the generic
"cannot tie an assertion" text: no named static limit, no named or comparable
boundary input, no spread-argument limitation, and no change-specific reason
such as literal inputs that give both versions the same value. A finding whose
related assertion compares against a dynamic expected value
(`typescript_dynamic_assertion_unresolved`) is included on purpose: that subset
covered 578 of the 877 corpus mutants in these two readings and was missed 12.1%
of the time, the same no-signal level as the rest. On the retained Stryker
corpus those readings were missed 8.4% and 14.2% of the time, against 7.2% for
`exposed`, 17.1% for the corpus and 24-25% for weak readings that name a missing
input or have no strong assertion. The shared effective severity shows a
configured `warning` for them as `note` (human digest and full render, `ripr
explain`, GitHub annotations, SARIF, LSP finding diagnostics), `Start here`
ranks them behind every other `weakly_exposed` or `reachable_unrevealed` gap of
the same file role and preview tier (those keys still lead, and a marked
finding's own repair route does not lift it) and ahead of `no_static_path`, the
unknown classes and `exposed`, and the check-JSON budget and the `Hidden:`
window use the same order. (A Rust `no_static_path` finding without a named limit
leads both, #21212.) They stay ahead of `no_static_path` and the unknowns
because a TypeScript `no_static_path` reading often named a gap the tests did
cover on the Stryker corpus, and an unknown names an analyzer limitation with no
repair route. Class, counts, the JSON `severity` field and gate decisions are
unchanged; the JSON `evidence` array gains the fact, and the canonical next
action follows the new `Start here` choice.

The digest states each fact once (#14308). A stage detail whose prose equals
the digest's `Missing check` / `Analyzer limit` value (after collapsing
whitespace, one terminal period and ASCII case) is left out of the two-line
window, the next detail takes its place, and the `N more detail line(s)` count
covers only the details not shown. Classification, `--format human-full`
and the machine formats are unchanged.

After the rule in "Which gap leads" (#21212), Start here ranks a finding with a
repair route ahead of one without. For a
stable finding the route is a recommended next step or suggested verify
command, and only when the finding is not static-limited: a static-limited
finding (`no_static_path`, the unknown classes, or a named static limit)
never prints a repair route, so its advisory next step does not rank it as
routed (#14266); for a Python preview finding it is a repair card from the Python
repair-card authority. A card-less Python finding therefore never hides a
carded one, so `check` does not report "no repair card" while `ripr pilot` and
`ripr first-pr` route a card for the same diff. Classification is unchanged.

Python findings that tie on every other key are ordered by what their line
does before file path and line number decide (#21460). A line inside a function
body comes first. An import, a decorator, a class or function header, a
module-level or class-level statement and the closing line of a statement come
after it: they stand above the code they introduce, so they used to win the tie
and `Start here` named `class Conf(Base):` or an import. The order between
classes does not change, and a declaration that is the only finding of its class
still leads.
A parameter on a line of its own (#22653, `cert: CertTypes | None = None,`) comes after
the body too: a call argument below it is where the value is used. It is known
by its annotation and a comma outside brackets and strings; a parameter
without an annotation keeps its place.
The first and the last line of an annotation that spans lines (`pre_load: (` and
`) = None,`) come after the body in the same way.
A line that also holds code keeps its place (#21952): a header with
its body on the same line (`def add(x): return x + 1`), a closing line that goes
on with the value (`) + 2`, `][:11]`), and a line that starts with `from ` and
imports nothing (`from error` of a wrapped `raise`, SQL text).

The digest's assertion line label reflects the assertion state. Boundary
(#10692): stage and producer prose that is shared with JSON (for example "No
strong discriminator was detected" and the Python preview next-step text) still
says "discriminator" in the default digest; changing it needs the shared producer
strings and the JSON contracts to move together. The "equality-boundary check is
missing" reason was reworded at its producer (#12907).

- `Missing check` — the finding is not `exposed`; the named
  discriminator is absent from the related tests (#10691: the digest says
  "check"; the internal word stays in JSON and specs).
- `Check (observed, advisory)` — the finding is `exposed` and the
  field carries an observation rationale instead of a missing discriminator.
  Preview-language classifiers record that rationale in the same field, so an
  unconditional `Missing discriminator` header would contradict the exposure
  class. Rust `exposed` findings carry no such entry and are unaffected.

The line carries the discriminator value alone; the label is not restated
inside it. `Finding.missing` mixes value-shaped entries, which the classifier
builds as `Missing check value: <value>`, with prose entries such as
`No strong discriminator was detected`. Rendering a value-shaped entry verbatim
under the label produced
`Missing discriminator: Missing check value: AuthError::RevokedToken`,
so the renderer strips that prefix and emits
`Missing check: AuthError::RevokedToken`. Prose entries carry no such
prefix and are rendered unchanged. This governs the human digest only; no
machine format reads the label.

The digest's `Why <class>:` line restates the stage evidence that placed the
finding in its class, so it must agree with the `reach` / `observe` evidence
lines rendered beneath it:

- `no_static_path` with reach `no` — `no related test was found that reaches
  this change` (the classifier's own reason; it never claims an output trace
  was attempted);
- `reachable_unrevealed` with reach `yes` and observe `no` — `a related test
  reaches this change, but no assertion observes the changed behavior`;
- `weakly_exposed` or `reachable_unrevealed` whose reach is not `yes` (weak,
  no, unknown, opaque or not applicable, including the weak-discriminator
  shortcut and a guard refusal) — `test reach to this change is not
  established`; callee-only reach keeps `no test is seen calling this change`
  (#7003). Neither claims a reaching test (#7330);
- any other stage combination for those classes, with reach `yes`, falls back
  to wording that does not deny a reaching test.

The bounded renderer selects at most one visible unsuppressed finding. The
selector is deterministic:

1. Findings are ranked by changed-file role first (#9346). The role is
   the producer-owned source-role model
   (`analysis::workspace::source_role`), built at this surface from
   layout plus the configured `[analysis] production_like_targets`
   opt-in (triage holds no Cargo target metadata, so declared targets,
   build scripts, and declared crate roots are not recorded here).
   Three tiers: (a) files that seed production findings — production
   subjects and opted-in production-like targets, the opt-in winning
   over the `tests/` layout exactly as the producer ordered it;
   (b) diff-only seeders (`seeds_diff_probes`) — reviewed behavior that
   seeds when changed but stays out of the production seam inventory,
   of which repository automation under root `xtask/src/` is the shape
   derivable at this surface; (c) evidence-role files (integration
   tests, benches, examples, fixtures). The demoted pair is
   (evidence-role file, unknown verdict): an unknown probe seeded by a
   test-file edit cannot lead over the decisive or weak production
   finding it accompanies.
2. Within production findings, an unknown probe (`static_unknown`,
   `infection_unknown`, `propagation_unknown`) shadowed by a decisive
   (`exposed` or `weakly_exposed`) production verdict covering the same
   changed behavior ranks behind that verdict (#9346). Owner identity is
   the producer-owned `probe.owner` (`<file>::<owner>`), with the
   canonical gap's `file`/`owner` pair as the same identity for findings
   that carry only the gap — but owner alone never shadows. Shadowing
   requires the same changed behavior (same changed file and line and
   the same behavior subject: the canonical gap's
   `file`/`owner`/`normalized_discriminator`, or the probe's changed
   expression where no gap is carried), or an unknown carrying no
   distinct change of its own (its recorded before/after delta is
   absent or behavior-neutral, as in the witnessed whole-function
   `static_unknown` seeded by re-adding the signature line unchanged
   or comment-only). Two independent edits in one function — for
   example a changed signature type bound and a changed predicate —
   name different subjects on different lines with substantive deltas,
   so the unknown keeps its lead and its limitation headline. A lone
   production unknown, or one whose decisive sibling covers a
   different owner, is likewise not shadowed.
3. Non-preview findings outrank preview-language findings. Among non-preview
   findings, a candidate-current `no_static_path` finding without a named
   static limit leads (#21212, "Which gap leads" below), with or without a
   repair route.
4. Non-exposed findings with repair routes outrank findings without repair
   routes. A static-limited finding counts as having no repair route, matching
   the route the screen prints, and all static-limited findings share one tier
   behind every gap and ahead of `exposed`, so the keys in step 6 order them
   among themselves (#14266).
5. `exposed` findings do not outrank non-exposed findings merely because they
   carry generic next-step text.
6. Gap metadata, related tests, missing evidence, confidence, exposure class,
   next step, path, and line provide stable tie-breakers, in that order. A
   finding with a next step leads an otherwise equal one without, so a changed
   constant does not lead the changed function below it (#20297). Class is
   compared even when step 4 put both findings in the same repair-route
   band, so two candidates equal through confidence order
   `reachable_unrevealed`, `weakly_exposed`, `no_static_path`, the unknown
   classes, then `exposed`, rather than by file path (#14266). The
   related-test key counts only a decision-set row linked above `low`
   relation confidence: a row joined by a shared name token or fixture
   affinity is advisory, so it does not lift a finding over a
   higher-confidence one (#14734). A row with no recorded relation
   confidence (an older artifact) still counts.
   Inside the shared static-limited tier one key comes before gap metadata: a
   `weakly_exposed` or `reachable_unrevealed` finding behind a named static
   limit ranks ahead of `no_static_path` and the unknown classes (#21212). It
   names a possible gap but carries no gap identity, while a change `ripr`
   could not classify does carry one, so gap metadata alone let an
   unclassified `let` line lead the weak return value below it.

Apart from the same-behavior shadowing in step 2, verdict order within one
file role is unchanged: an unshadowed production unknown still leads a
production `exposed` finding, so `no_actionable_gap` keeps meaning
only-exposed-selected (or only shadowed unknowns remain), a production
unknown keeps its lead over a decisive test-file finding, and when every
probe is unknown the selected unknown still yields the `static_limited`
state. Classification is unchanged; only the selection order moves
(#9346).

#### Which gap leads

A Rust `no_static_path` finding that is candidate-current and carries no
`static_limit_kind` is an unexplained missing path: ripr sees no test reach the
line and names no reason it might have missed one
(#21212, `output::gap_order::is_unexplained_no_path`). It leads the other findings
of its file role in `Start here`, the editor's shared lead and the canonical next
action. It also leads the findings kept under the JSON byte budget and the rows
kept when the hidden list is cut, which have no file role.

The rule does not take a repair start away. When the selected line has no start
and the gap it leads ahead of has one, `Start here` prints that start under "ripr
can start a repair for another gap in this change (<file>:<line>)", beside the
selected line's own refusal if it has one, the JSON keeps it on that finding's route while the
byte budget keeps the finding, and `ripr repair` without an id takes it. When the selected line has a start of its
own (a function nothing calls), that start is the one offered and taken. `ripr pilot`, the agent brief and
the pull request comments keep their own order (RIPR-SPEC-0237): they rank the
gaps a repair can start from, so they can name a different line. `--format agent` still
lists such a line under `limits=`, not as a gap, unless nothing calls the
function, so its `next=` can name another line too.

The rule is measured. Changed lines of published releases were edited one at a
time and each package's own tests were run; a line is a real gap when the tests
still pass with it broken. In the first round (129 Rust releases) 38 of 45
unexplained lines were real gaps, against 21 of 70 `no_static_path` lines with a
named limit, 98 of 278 weak lines and 34 of 83 unrevealed ones. The rule was then
checked on crates not used to find it. It changed the first finding in 107 of 800
releases, and 69 of those, from 58 crates, could be scored: the new first line
was a real gap and the old one was not 24 times, the reverse 6 times. The
line the rule puts first was a real gap in 55 of 69 cases.

Two wider orders were measured and not adopted. Putting every `no_static_path`
finding first gained 2 of 78 changes on the held-out half and turned 35 of 83
Rust first screens from "a test gap" into "ripr cannot tell". Putting weak before unrevealed gained nothing. Python and
JavaScript showed no reliable gain, so preview languages keep their order.

Possible gaps (`weakly_exposed`, `reachable_unrevealed`, `no_static_path`) that tie
on every key before file path are ordered by the kind of change (#21212): a changed
condition (`predicate`) comes first, then a changed field value (`field_construction`),
then every other kind. A line that holds one fixed text (`title: "New",`) gains
nothing, unless the old line is known and held another value: a new label is rarely the
first test to write. It is the last key before path and
line in `Start here` and the editor's shared lead, so it never changes the exposure class
or the repair start that leads. The `Hidden` list and the findings kept under the JSON byte budget keep
their order, and no finding is hidden by it.
The rule picks the line: when that line holds several tied findings, the first of them
leads as before, with its test stub and next step.

This rule is measured too. On 33 merged pull requests with a known real gap,
`Start here` named a real gap in 12 instead of 9: three Python pull requests gained and none
lost. Changed fields first, without the condition, also reached 12 and with other
pull requests, but in a small change it named a new label before a moved boundary. The
effect is small, and the field step was picked from about 50 orders by a
single property, so part of the gain can be luck. Putting removed calls and
side effects last was measured too and dropped: it won one more pull request and lost
one whose first finding was right.

The selected finding's `Next step` is never truncated, because the guidance
ends with its remedy (#4323). Text within the digest line budget stays on one
line; longer guidance wraps onto four-space continuation lines.

After the drill-in commands, a selected Rust finding that is not `exposed` and
whose probe family is `predicate`, `return_value`, `error_path`, or
`match_arm` gets one more block, `Write a test for it:` (or `If no existing
test covers it, start one:` when the state is `static_limited`, when an
unexplained missing path in a function the workspace calls leads, or when no test's reach is confirmed, because the text above then says to look at the existing
tests first, #21212; not when ripr found no tests at all), naming
`ripr agent stub --root <root> --at <file>:<line> --kind <family>` (#5355,
#5471), where `<family>` is the finding's probe family. That command
resolves the finding location to the gap in the same function and prints a
compiling test stub, or a named refusal. When the finding line holds no seam
of its own, the resolver finds the nearest gap, which `ripr agent stub`
refuses as `no_gap_at_line` unless `--nearest` is passed (#11978), so the
printed `<line>` is that seam's own line rather than the finding line, and only when asking for that
line resolves to the same seam with no substitution note; otherwise no route
is printed. For `--kind return_value` only, a finding line with no
return-value gap gets a direct stub for that line's return probe or a named
refusal instead of substituting the nearest return-value gap (#8444 item 2).
The MCP `stub_route` command is stricter: when the finding line resolves only
to another line's gap (which the CLI refuses without `--nearest`), it names no
command. A seam whose span contains the requested line is that line's own gap
and is not refused; MCP names that seam's line. A command for another line on
purpose (a changed constant's consumer) carries `stub_route.at_target`.
A changed constant's command names the consumer's line and seam kind, the
ones `check` prints; when `check` prints no command there, MCP names none.
The `no_gap_at_line` refusal offers `--nearest` only when that rerun yields a
stub; otherwise it names the weak test or the refusal and `ripr check`.
A line that holds only the text of a command-line help setter (clap's `help`,
`long_help`, `about` and the like) refuses as `help_text` (#22540): the text
appears in the printed help, not in a value worth comparing. The file's code
has to name `clap`; the same method name on another builder keeps its stub.
A changed constant routed through a consuming function follows the
same rule for the consumer's seam line (#8444). Side-effect, call-deletion,
field-construction, and static-unknown families never get the block, because
the stub producer refuses them.

When the stub that command prints already holds inputs ripr derived from the
changed comparison, the block names them on one line above the command,
`Inputs from the changed code: <name> = <value>, ...` (#20283), in the stub's
order and under the label `ripr agent stub` prints for the same stub. The
line restates that stub: it comes from the stub `check` built to validate the
route, it is spelled single-line and terminal-safe, and it does not change
the finding's class, readiness, routes or JSON. A stub that derived no input
adds no line. The line accompanies `--at` for the finding's own function
and the single changed comparison below (#22054). A changed constant
routed to a consuming function and other `--seam-id` commands still print
without inputs. The line stays equal to the stub command's own line.

When several comparisons share a line, `check` offers one test if exactly
one validated choice has a known old side and that choice needs `--was`.
The command keeps `--seam-id` because `--at` still cannot choose between
comparisons. Each finding uses its own evidence for the test heading above.
A hidden row retains its finding ID and asks the reader to check existing
tests first when coverage is uncertain, unless ripr found no tests.
Otherwise the list stays in order, including when a whole new guard gives
several comparisons an old side but only one needs `--was`. The repair
decision and JSON `stub_command` remain unchanged.

A named input gives the old and the new condition different answers (#21814).
`check` rebuilds the old function from the diff and reads the condition the
finding's comparison replaced only when that condition is all that changed in
the function, token for token:

- the old expression in the same place;
- `true`/`false` for an operand added to an `&&`/`||` chain;
- `false` for an added `if`, `else if` or guarded match arm whose branch is
  new, and `true` when the added condition guards code that ran before. Two
  guards added together leave it unknown, because the other one still answers;
- for a changed constant, the consumer's comparison with the old literal,
  when the consuming function did not change. `ripr check` then prints the
  `--kind predicate` stub, also where the comparison decides a returned value
  (#22282).

Every other constant the function reads must be unchanged as well, through the
constants and `const fn`s it is made of, its imports and the diff's other files.
When one of them is declared outside the function's file, the diff must also
delete no Rust file. These changes are not noticed: a `const fn` that came from
a deleted file, a constant that an unchanged file re-exports, a re-export in
another file that now names another `const fn` or module, a new import there
that shadows a glob, a glob inside braces, and an enum discriminant.
Otherwise the old condition is unknown: a rewrite such as swapped branches or
a clamp turned into a guard can give the same result at the value the
conditions alone would suggest.

When the new boundary does not separate the two, the stub takes a value that
does, and the printed command names the old condition with
`--was CONDITION`, on the `--at` and `--seam-id` forms, in every listed
choice and in the JSON `stub_command`. When the boundary does separate them,
the command stays as it was. A wholly new function keeps its boundary value; a renamed or
moved one is not new, and none is taken for new when the diff deletes a Rust
file or takes a function that is not a test out of one.
When the diff does not settle the old condition, the line is omitted, because
the boundary value may pass on both versions.

The check pipeline runs that same `--at` resolver for the selected finding
before rendering (#5471), with the configuration `ripr agent stub` loads for
the same root. For a file under the root and a `--kind`, which the printed
route always carries, candidate selection reads the seams of that one file
from a parse of the file alone, with no workspace index, test evidence, or
seam classification used to pick the seam. Once selected, the exact classified
entry owns placement and its refusals, including integration-file targets and
unresolved cross-language targets, so the printed route and the command agree.
(A bare `--at`, with no finding vouching for the location, classifies that one
file and tries only its reported gaps.) Candidates are the seams
on the finding line, then the seams in the same function nearest first,
limited to seams whose kind matches `--kind` (the one seam kind each of the
four families names: `predicate` boundary, `return_value`, `error_path` error
variant, `match_arm`), so a seam of another kind never answers for the
finding. Two equally near seams of that kind whose source spans do not nest
(`a > 10 && b > 20`) are refused with their seam IDs rather than guessed.
Concrete match arms use their parser ranges, so a long pattern cannot make
its sibling arm on the same line appear nested. The stub then follows the
selected classified entry's inline or integration-file placement. The block is
printed only when the resolver produces a stub. When the repair route for the
same selected finding refuses because its bound seam is gripped whole
(`ripr repair` has no gap to start from; #19534 item 1, #10702), no stub
command is printed for that finding on any check surface, human or JSON: the
conflicting-evidence advisory and its Next step are the whole follow-up, and
a stub beside them would offer a test for a gap repair already counts as
noticed. Hidden rows keep their own stub routes. When it refuses, the block is replaced by one line,
`No test stub here: <reason>`, naming the producer's refusal. When that
finding also prints no repair start, one further line follows (#10710):
`Write this test by hand: <what to call and assert>. ripr has no repair
route for this kind of change yet, ...`, so a gap with neither route never ends
without a named next step; beside a repair advisory that names its own route or
recovery (several binding seams, a not-ready packet, the seam budget, a
classification failure, an unavailable gap route, an unreadable config, or no
binding seam while the file holds seams, which points at `ripr pilot`) the
step omits the "no repair route" clause. For a changed predicate the step names
inputs that fit its shape: just below, on and just above the limit for an
ordering comparison; equal and different compared values for an equality with
no ordering operator; the true and false sides for a condition with no
comparison. String literal contents are ignored, and an angle bracket left
after removing `=>`, `->`, `<<` and `>>` (an ordering operator, a generic
argument or a mixed predicate) keeps the limit wording (#14349). When test
reach to the change is not confirmed (reach is not `yes`, or is callee-only),
the line instead opens `Check the existing tests first: ripr could not confirm
that any test reaches this change, ... If none checks it, write this test by
hand: ...`, so it agrees with the Next step above it; real mutation runs caught
most changes read this way (#2379). A refusal that already names the existing test to
strengthen (the weak-assertion pointer) gets no such line. When the proposed
boundary input has the same known return value under both comparison operators,
the guidance asks the reader to inspect the intended behavior and look for a
distinguishing input or observable side effect before adding a test. When several seams
share the line and exactly one is the finding's changed expression, the block
prints the stub command for that seam (`--seam-id`) instead of listing the
others, so every printed `ripr agent stub` command produces a stub. When the
function has no seam of that kind, nothing is printed. When the location is
ambiguous and ripr cannot narrow it to a validated stub (more than eight seams
to check, an inventory that cannot be classified, or a seam missing from it),
the block prints `No test stub here:` with a plain reason that lists no seam ID
and no command. For ambiguous choices in one scoped file, a check evaluates the
union of eligible seam IDs from the displayed rows once against the full
evidence corpus. Each row retains its candidate order and its own eight-seam
limit after expression narrowing (#15682). A seam that is not a reported gap is worded as a stub target
that is not a gap in the seam view, with a pointer to strengthen the existing
test, and gets no hand-written step. The resolver reads the files on disk, so a check
that analyzed other bytes (`--candidate-tree`, or a committed-history diff
that read HEAD content behind uncommitted edits) prints no route, and neither
does a finding whose expression is not on disk in the function holding its
line (a `--diff` patch that disagrees with the checkout, or a removed line). Only the
default human format runs the resolver; JSON and `human-full` output are
unchanged.

A direct `ripr agent stub --at` value with two numeric suffixes
(`src/lib.rs:12:4`) is refused with the `FILE:LINE` form and an example rather
than read as a path ending in `:12` (#15259).

When the file has seams but the function has none of the requested family,
a direct `ripr agent stub --at FILE:LINE --kind FAMILY` refusal names
`FAMILY`, rather than the internal seam kind (#6689). Its `nearest:`
suggestions are filtered to that family before the five-entry limit is
applied. If the file contains only other families, the suggestions are empty.
An empty list renders as `nearest: none`. A suffix selector searches reported
gaps rather than every seam shape; an empty list must not claim that a filtered
family has no seam in the file.

A stub owner parameter typed `impl Into<T>` (plain, non-generic `T`) is declared
as `T`, and `impl AsRef<str>` / `impl AsRef<[u8]>` as `&str` / `&[u8]` (#8361).
Any other `impl Trait` parameter, including `impl AsRef<Path>` whose `Path`
could be shadowed, still refuses as `parameter_unsupported`.

A stub for the `fmt` method of a `std::fmt` trait formats the value and
compares the text. When the changed arm belongs to `match <formatter>.align()`
and its whole pattern is `Some(..Alignment::Left|Center|Right)`, the format
spec names that alignment and takes a `width` fill-in
(`std::format!("{subject:^width$}")`), because `Formatter::align` is `None`
for a spec with no alignment and the arm would never run (#17744). The arm
must have no guard or attribute, every earlier arm must be `None` or another
alignment written the same way, and the formatter parameter must not be `mut`
or rebound before the match. Any other arm keeps the plain spec.

A stub owner that takes a `&mut fmt::Formatter` parameter and is not the `fmt`
method of a trait impl refuses as `formatter_parameter` (#18827): a test cannot
build a `Formatter`, so the stub would hold a `todo!()` nobody can fill in. The
reason names the way out, which is to call the owner from a small type's
`Display::fmt` in the test and assert on the formatted string, and the
hand-written test step of `ripr check` says the same. The parameter is matched
by spelling (`Formatter`, `fmt::Formatter`, or the path through `std`, `core`
or `alloc`), so a file's own type of that name is refused too and an aliased
import is not. A trait impl's `fmt` method is left as it was: a `std::fmt`
trait's `fmt` that the formatted-string rule recognises keeps that stub
(#15802), and any other trait impl method named `fmt` keeps its direct-call
stub, which is a remaining limit.

A method stub placed in an inline test module builds its receiver from a
constructor instead of a labelled `todo!()` when one is established
(#8361, #14825). A constructor is an associated function of an inherent impl
of the same self type, beside the owner's impl in the same module, that takes
no `self`, has no type or const generics, is not `async`, `unsafe` or
cfg-gated, and returns `Self` or the type. No receiver is built when the
target test module declares or imports another item of the type's name,
including a module or `extern crate`, or holds any glob import other than
`use super::*;`, an import of that name or a glob inside a nested module, an
item-position macro call (including `include!`), or a macro definition that
mentions the name (a macro call inside a function body, such as `assert!`,
does not count); only `use super::Type;` and `use super::*;` outside a nested
module are known to name the owner. The check is syntactic: a statement macro
defined outside the test module, or an attribute macro, that emits an item of
the type's name inside the scope is not seen.
In order:

1. the first call in the target test module to such a constructor whose
   arguments are all literals with no control characters, written directly in
   a `#[test]` function body (not inside a closure or `async` block) that is not `should_panic`
   and is not a ripr stub, and not under `cfg` or `cfg_attr` on the test, a
   statement or a nested module; the test runs the call on every pass
   (#21745): it carries only `test`, `allow`, `expect`, `warn`, `deny` or
   `doc` attributes (not `ignore`, which is collected but not run, and not a
   path attribute such as `#[tokio::test]`), the call sits under no `if`,
   `match`, loop, `let .. else` block or `&&`/`||` and in no labeled block
   with a `break` before it, and before it in the test comes no `return`
   or `?` (an earlier macro's tokens included) and no macro that may
   expand to one (#23318): every macro before the call, and every macro
   called in its tokens, is an unqualified one from the input copy's
   standard list (so `include_str!`, a qualified `std::println!` and
   `assert!(skip_if_offline!(..))` refuse, while `assert_eq!(v, vec![1])`
   does not), the file defines no macro named like one of those macros, no
   `use` path or rename in it ends in the name of one of those macros or
   of an attribute the test carries (so `use tokio::test;` refuses every
   donor of the file), and it has no `#[macro_use]` when a macro comes
   before the call. A glob import, another file's macros and a diverging
   call before it (`panic!()`, `todo!()`, `process::exit`) are not read; the
   test function is an item of the test
   module itself (not of a module nested in it, and not declared inside
   another function, a `const` block or an impl), and
   the module imports the owner's module or type as a plain unattributed
   item (`use super::*;`, `use super::Type;` or `use super::Type::{self};`),
   or the calling test's own body holds exactly `use super::*;`,
   `use super::Type;` or `use super::Type::{self};` as a plain statement,
   since without it the call may name a prelude type such as `Vec` (#21677);
   the call is copied with its arguments;
2. a no-argument constructor named `new`, `empty` or `default`, in that order;
3. `<Type as ::core::default::Default>::default()` for a `#[derive(Default)]`
   type spelled without generic arguments, in a file that declares or imports
   no other item named `Default`. A hand-written `impl Default` is not read
   (its trait path is not resolved), and the `::core` path assumes edition
   2018 or later, where `core` is in the extern prelude.

Otherwise the receiver stays a `todo!()`. The receiver line carries a comment
naming its source, and human output prints it on a `Receiver:` line; the JSON
document is unchanged apart from `text` and one fewer `fill_ins` entry. The
expected value stays a `todo!()`. A second run over a stub this version wrote
recomputes the same text and reports it already written. A stub written by an
earlier version, whose receiver is still a `todo!()`, does not match the new
text, so a rerun writes a second stub with a `_2` suffix beside it; delete or
fill in the old stub first. Human output also escapes control and bidi
characters in the stub text and in the `Inputs`, `Receiver:` and `Fill in:`
lines, since they carry repository text.

A boundary stub on a string's length writes a string whose length sits on the
boundary instead of a labelled `todo!()` for that `&str` parameter (#8361), for
example `s = "xxx"` for `n <= MIN_LEN` after `let n = s.chars().count();` with
`const MIN_LEN: usize = 3;`, or `a = "ab"`, `b = "cd"` for `a.len() > b.len()`.
The string is `x` repeated (so its byte length and char count agree), and is
written only when:

- one side of the changed comparison is `p.len()` or `p.chars().count()` for
  a `&str` parameter `p`, or a local the body binds exactly once, by an
  immutable top-level `let` with no attribute before the comparison, to one
  of those and never assigns;
- the other side is a non-negative integer literal, a file-root `const` of
  integer type whose value is such a literal (for an owner outside any inline
  module, with no other item, import, rename or item macro of that name), or
  the length of a different `&str` parameter, which gets the same length and
  other text;
- the length is at most 64;
- the parameter is not declared `mut`, and nothing before the comparison
  rebinds it, assigns it or names it inside a macro call;
- the owner (and any enclosing function) calls no macro and declares no
  `use` or nested item, since a macro may bind a local or emit an item of any
  name and a block-level `use` or item shadows a name for its block; a
  `const` bound also needs no attribute on the const (a `cfg` may remove it
  from the test build) and no generic parameter of the owner or an enclosing
  impl or trait that could shadow it.

A boundary stub that writes the inputs its comparison reads copies the owner's
other parameters from an existing test instead of leaving them as labelled
`todo!()`s (#8361), for example `amount = 10_000` from `assert_eq!(tax_cents(10_000,
825), Ok(825))` beside `rate_bps = 10_000` for `rate_bps >= 10_000`. A comment
above the inputs and an `Other inputs:` line name the test they came from, and
the expected value stays a `todo!()`. The values are copied only when:

- the owner is a free function, or a method or associated function of an
  inherent impl (#17454; a trait impl method takes no copy), and the stub goes
  into an existing inline test module, or, for a crate-root free function,
  is appended to an existing `tests/` file (see the last paragraph of this
  list's rules below);
- the call is the first one in that module, in source order, that meets
  every condition here: it targets the owner (see below) with one
  literal argument per parameter, and it is authored at the top level of the
  test's own body, as a statement or `let` initializer or as an asserted
  operand (not a message argument) of a statement `assert!`, `assert_eq!` or
  `assert_ne!`; when both operands of one assertion are such calls, the
  second is read if the first does not meet the conditions in this list
  (#17454);
- it sits in a `#[test]` function that is not `should_panic`, `ignore` or a
  ripr stub and carries only plain attributes (`test`, lint levels, `doc`),
  outside closures, `async` blocks and `cfg`, with no `return` or `?` before
  it in the test (an earlier macro's tokens included) or inside the
  assertion holding it;
- the owner, its impl and any module around it carry only plain attributes (lint
  levels, `doc`, `inline`, `must_use`, `cfg`), since an attribute macro may
  rewrite the body;
- the owner has no `mut` parameter and the file never names
  `overflowing_literals`, so no input is reassigned and no literal wraps;
- each copied literal fits its parameter's declared type as written: an
  in-range integer literal for an integer type, a float literal for `f32` or
  `f64` that stays finite, `true`/`false`, a char literal, a string literal for `&str`, a byte
  string for `&[u8]` (an alias or any other type takes no copy), and no name
  the file declares or imports shadows that primitive type, or the primitive
  of any other parameter, since a guard reads each parameter as its primitive;
- the copied values do not steer the owner away from the statement holding
  the changed comparison (an earlier guard on the written inputs alone is
  outside this check, as it is for any boundary stub): each earlier statement that names a copied
  parameter (including a `{name}` or `{:name$}` format capture, read after escapes are decoded) is an `if` without `else`
  whose condition evaluates to false with every integer literal in it
  fitting each integer type in play (a parameter it names or a literal's
  suffix, plus `i32` when a literal is unsuffixed), no earlier statement binds the
  name of a written or copied input, nothing before the
  comparison calls `include!` or a macro other than a standard one (which
  may read a copied value without naming it), and the comparison's own statement is not a
  `let`, does not hold the comparison inside an assignment (a tail one included), a closure or an
  `async` block, and names a copied value only after the comparison;
- a free owner is called by its bare name; a method or associated function as
  `Type::name(..)` (a method takes its receiver first, as a local, call or
  struct literal that may be borrowed; it is not copied), or a method as
  `receiver.name(..)` where the receiver is provably `Type`: a `Type { .. }`
  literal or `Type::constructor(..)` call, or a local the test binds exactly
  once, by a top-level `let` before the call that is annotated `Type` or
  initialized with one of those (a constructor is one the receiver rules
  above admit, with any arguments). A spelling with generic arguments or a
  turbofish takes no copy;
- a method or associated function takes a copy only when the module holding
  its impl also declares the type, with no type or const parameter, so no
  other instantiation can hold a method of the same name;
- `receiver.name(..)` takes no copy for a `&mut self` owner: method lookup
  tries by-value and `&` receivers first, so a trait `&self` method, possibly
  a default method declared in another file, wins over it (the
  `Type::name(&mut x, ..)` form is still copied). For a `&self` owner it takes
  no copy when the file declares or implements a trait method of that name, or
  implements, for any type, a trait other than `Clone`, `Copy`, `Debug`,
  `Default`, `Display`, `Drop`, `Eq`, `From`, `FromStr`, `Hash`, `Into`,
  `Ord`, `PartialEq`, `PartialOrd` or `TryFrom` (which type an impl is for is
  not read, since an alias or a rename can make it the owner's). Those names
  count only when written bare or from `std`/`core` (so `fmt::Display` after
  `use std::fmt;` takes no copy), and the file neither declares a trait of
  that name nor imports the name, or a glob at any depth of a `use` group,
  from outside `std`/`core`; only a `super::*` or `self::*` glob inside an
  inline module is exempt. A `use std::.. as Name` rename counts as importing
  `Name`. In a file that may itself bind the name `std` or `core` (a module, a
  `use` or `extern crate` rename, or a `use` outside `std`/`core` that names
  `std` or `core` anywhere in its path, such as `use crate::core::Engine;`)
  no trait name counts as standard. One case
  stays unverified: a by-value trait method of the same name whose impl sits
  in another file or comes from a macro or derive. It needs a name clash with
  the inherent method, and the stub's own call resolves the same way the
  copied test call does: a test whose own body holds a `use` takes no
  `receiver.name(..)` copy, since that import would not reach the stub. A
  path with a leading `::` (`::Type::name(..)`) takes no copy either;
- for a method or associated function, the test module itself imports the
  owner's module or type (`use super::*;`, `use super::Type;` or
  `use super::Type::{self};`) as a plain item of the module, with no
  attribute, and the copied call sits in no nested module: an import inside
  a function body, under a `cfg` or in the parent of a nested module may not
  reach the call, which may then spell a prelude type of the same name, such
  as `Vec`;
- the copied call sits in a `#[test]` function that is an item of a
  module: one declared inside another function, a `const` block or an impl,
  or in a module declared inside one of those, is never collected, so it
  never ran. For a free function the call
  is the bare `name(..)`; `::name(..)` takes no copy;
- nothing in the module declares, binds, imports or renames another item of
  the owner's name (for a method or associated function, of its type's name)
  (a local inside a test ripr wrote cannot reach another
  test's call, so it does not count);
- the module calls only standard macros (`assert_eq!`, `vec!`, `println!` and
  the like), since another macro or `include!` may emit a function of the
  owner's name, and the file defines, imports or `#[macro_use]`s no macro of
  a standard macro's name;
- the test module, on it or inside it, carries no attribute other than the plain ones, `cfg`,
  `should_panic`, `ignore` and standard `derive`s (and no import or rename
  takes a standard macro, derive or attribute name such as `test`), since an attribute or
  derive macro may emit a function of the owner's name; macros defined in
  another file (a crate-root `#[macro_use]` or `macro_rules!`) are not seen,
  and the type check above still keeps the stub compiling.

A stub appended to an existing `tests/` file (#17454) copies under the same
rules, read against that file as a whole, with the owner's own conditions
(its attributes, `mut` parameters, guards before the comparison) read from
the owner's file, and with these in place of the inline module's `super`
import rule:

- the call is the bare `name(..)` when the file imports the owner as a plain
  unattributed top-level item, `use krate::name;` (also as a leaf of a
  `use krate::{..}` list) or `use krate::*;`, where `krate` is the name the
  stub's own import uses; or it is `krate::name(..)`;
- when the file holds a glob import of the crate anywhere outside a written
  stub (a test ripr wrote that still holds one of its `todo!("ripr: ..")`
  fill-ins; once they are all filled it reads as any other test) and the owner's file holds a macro or a re-export (a `use` with any
  visibility), no copy is taken in either form, since the glob would also
  import an exported macro named like a standard one; with the glob present,
  `krate::name(..)` takes no copy when the owner's file declares anything
  named `krate`;
- nothing in the file declares, binds or renames the owner's or the crate's
  name (a local inside a written stub does not count), imports either from
  another path (including as `other::name::{self}`), or holds a glob import
  of anything but the crate;
- the file has no `extern crate`, no macro definition, no inner attribute
  other than a lint level or `doc` (`#![cfg(..)]` may leave it uncompiled),
  and the call is not inside a nested module.

In either placement, when the stub with the copied values would be refused
because both comparison operators return the same value for them, the stub is
written without the copy and those parameters stay fill-ins (#17454): the
existing test's values say nothing about other inputs. Only a same-value
result that holds without copied values refuses the stub.

Not read: a `[[test]]` target with `harness = false`, where `#[test]`
functions never run, and macros or re-exports in other files of the crate.

The JSON document changes only in the stub `text` and `fill_ins`; the copied
values appear on the human `Other inputs:` line.

A match-arm stub writes the input the changed arm's own pattern names instead
of a labelled `todo!()` for that parameter (#8361), for example `ev =
Event::Fail` for `(State::Running, Event::Fail) => ..` on `match (self.state,
ev)`, or `n = 2` for `2 => ..` on `match n`. The value is written only when:

- the scrutinee is a bare parameter or a tuple of bare parameters and `self`
  fields of the stub's owner function, the match is not inside a closure,
  the seam sits on the arm's own pattern (not a nested `match` in its body),
  neither the arm nor an earlier one carries an attribute such as `cfg`,
  and the arm has no guard;
- the parameter's sub-pattern (the first alternative of an or-pattern) is an
  integer, char, bool or, for a `&str` parameter, string literal without
  escapes or a raw prefix, written exactly as the arm spells it; or, in an
  inline test module that sees the owner's items, a two-segment
  `Type::Variant` path naming a unit variant of the one enum the file
  declares under the parameter's declared (non-reference) type name, when no other item, rename, import other than through `super::`
  or `self::`, or item-position macro gives that name another meaning;
- every earlier arm differs from it at some position by a provably different
  value: integers compared by parsed value, unescaped char and string literals
  by text, distinct unit variants of that same enum. A constant, range,
  binding or other pattern counts as possibly equal;
- the owner's parameter is not declared `mut`, no `const`, `static` or `fn`
  of its name sits in the body, and nothing before the match rebinds it
  (`r#n` included), assigns it or names it inside a macro call.

When the arm also constrains a `self` field (anything but `_` or a plain
lowercase binding, since a bare `RUNNING` may be a constant), the receiver
line names that state (for example "set it so `self.state` matches `State::Running`"),
because a built receiver may start in another state. The input reaches the
arm once the receiver is in that state; the expected value stays a `todo!()`.
Human output lists the inputs on the `Inputs from the changed code:` line.

The `expected` fill-in's label names what the owner returns for the stub's
written inputs when a small evaluation decides it (#8361): "(the changed code
returns `C`; with `>=` it returns `N`; keep the intended one)", where `N`,
for a relational-boundary seam, is the result with the changed comparison's
operator replaced by its neighbor (`>`/`>=`, `<`/`<=`). The stub never writes
either value as `expected`, since the change may be the defect; it still
stops at that `todo!()`. The evaluation applies only when the owner has no
receiver, type generics, `async`, attributes or `mut` parameter type, its
body holds no `let`, assignment, closure, macro call or nested item, and the
path for the written inputs is decided by:

- `if` statements and tails (with `else`/`else if`), `return` and blocks;
  a statement-position block whose tail is not a `return`, or any statement
  with an attribute, refuses;
- a `match` on a written parameter whose arms up to the taken one are
  literal, unit-variant or `_` patterns without guards or attributes;
- conditions comparing a written parameter with an integer, bool, char or
  string literal (`<`, `<=`, `>`, `>=`, `==`, `!=`), combined with `&&`,
  `||`, `!` and parentheses;

and the returned expression on that path is a constant: a literal, a unit
variant of a file-local enum (inline test module only), `None`, a tuple of
constants, `Some`/`Ok`/`Err` of one constant, a written parameter, or integer
arithmetic on written parameters and literals (#17454): `+`, `-`, `*`, `/`,
`%`, unary `-` inside them, parentheses and `as` to an integer type, read by
the same evaluator that compares two results below. The label then names
the computed value (`n * 2` for `n = 10` reads `20`). No value is named
when a step leaves the range of the type an operand shows, since the code
panics or wraps there (`MIN % -1` included), when a division has a zero
divisor, when no operand shows a type (two literals alone), or when a
parameter in the expression is written with a type that is not an integer
primitive (an alias hides its range), or when the file declares or imports
a name spelled like an integer primitive. A file
that redeclares, imports or renames `Some`, `Ok`, `Err` or `None` by name
refuses.

With `--was CONDITION` (#21814), a predicate-boundary stub picks its inputs
by evaluating both conditions. `CONDITION` is the old comparison, `false` for
an added guard or `||` operand, or `true` for an added `&&` operand; text that
is not one Rust expression is a usage error, as is a `--kind` other than
`predicate`. Integer parameters and `&str` lengths compared with an integer
literal, a file-root constant or each other are tried at the new limit, the
old limit, up to two steps from each, then next to the function's other integer
literals, inside the parameter type's range. A length in characters and one in
bytes are not compared with each other. No argument is copied from an existing
test, and the receiver is left open when the comparison is one part of a longer
condition. The new limit keeps the text described above. Otherwise:

- the `expected` label reads "with the old `C` it returns `N`", or "without
  this condition it returns `N`", instead of naming the neighbor operator;
- an input for which ripr can tell that the owner returns the same value
  either way is skipped: equal constants, equal integer arithmetic that stays
  in its type's range, or a return reached before the comparison. When none is
  left the stub is refused as `same_old_output`. A result ripr cannot evaluate
  (a helper call, a `let`, an input the stub leaves open) is not checked;
- an input at which another operand of the same `&&`/`||` already decides the
  condition is skipped too, and one that such an operand reads in a way ripr
  cannot evaluate (`s.len() > 1 && s.starts_with('0')`, or a local variable) is
  stated, not written, unless that operand also reads an input still open;
- `x.is_empty()` is read as `x.len() == 0` for a parameter of a standard
  string, slice or collection type;
- two conditions that agree for every value are refused as `same_condition`;
- an input that cannot be written as a value states the condition in its
  fill-in label, and two conditions that cannot be compared are named
  together ("so that `A` and the old `B` give different results"). It never
  falls back to the new boundary.

Without `--was`, a predicate-boundary stub's `warnings` (and human output) say
that its inputs sit on the new boundary and how to name the old condition. A
`--was` that leaves the inputs unchanged is disclosed the same way. So is one
compared with a single part of a longer `&&`/`||` condition, and a `true` or
`false` for a whole one, since another part may be what changed.

Direct JSON stub refusals distinguish an absent selector (`seam_not_found`)
from a suffix naming several files or disjoint same-kind seams that tie
(`selector_ambiguous`). Both remain decisions (exit 3), with the schema
`0.5` refused envelope on stdout, human guidance on stderr, and no stub
write. Unresolved identity/disclosure fields are explicitly null and warnings
are empty. An exact path or a suggested seam ID can select one behavior;
nested seams remain governed by the existing nesting rule (#7762).

After root and configuration admission, but before selecting seams, a direct
`--at` path that does not route to Rust is
refused as `unsupported_language` (#10716), with or without `--kind` and
including under `--write`. This capability refusal makes no claim about a
check finding's presence or exposure and does not diagnose a non-Rust file
as malformed Rust. It names the language when recognized and an ordered
manual route: use the finding's test file/node and verify command when
available, add or strengthen the test by hand, run the native test command,
then refresh with `ripr check`. It does not ask the user to re-list Rust seams.
The new refusal spelling requires stub schema `0.4`; the field set is unchanged,
unresolved identity/disclosure fields stay null, and warnings stay empty.
Supported Rust, absent Rust selectors, and malformed Rust keep their distinct
existing outcomes. No Python or TypeScript stub generator is introduced.
Configuration failures retain exit 2 before this capability decision, including
an unavailable Python adapter selected by automatic project detection when no
`ripr.toml` is discovered, or a malformed `ripr.toml`.

For an integration-file stub, `run_command` names the effective cargo test
target (#8794): an explicit `[[test]]` entry for the file supplies the name,
otherwise the auto-discovered name when discovery is enabled for the package
edition. When the target name is not established (`autotests = false` without
an entry, edition-2015 packages whose explicit entries disable discovery,
`harness = false`, a name-only entry whose `tests/<n>.rs` and
`tests/<n>/main.rs` both exist, an unusable `path`, a shadowed name, or
`required-features`, which is omitted conservatively without default-feature
resolution) the command is `null` and the human output says so. A
`tests/*.rs` file left undeclared under `autotests = false` is not a Cargo
target at all, so its tests are not related tests (RIPR-SPEC-0356, #14972)
and the stub is placed as if the file were absent.

The stub producer covers free functions and methods of inherent or trait
impls at module level whose generics are lifetimes only; a trait-impl method
is called as `<Type as Trait>::method(..)` (#5471). A changed field of the
struct literal the owner returns gets a stub asserting the whole return
value. Among several inline test modules gated by plain `cfg(test)`, the stub
goes into the one naming the owner, else the nearest after it, else the
nearest before; modules gated by more than `cfg(test)` are never chosen. Impls
with type or const generics, impls local to a block, owners behind a cfg in
their own file that a plain `cargo test` build may not enable, and fields of a
literal the owner does not return are refused by name. A cfg on the parent's
`mod` declaration refuses too, unless the package's default features switch it
on (#22726): `cargo test` compiles that file.

### Triage states

| State | Meaning |
| --- | --- |
| `top_gap` | A non-preview, non-exposed finding was selected as the first safe repair or inspection candidate. The human action line is the instruction itself (#14173, #20589): when the selected finding's digest carries a `Next step` line, that line (label, text and any wrapped continuation lines, unchanged) is printed directly under `State:` and is not printed again in the digest below; when the digest carries none, the line is `Safe next action: look at the reason and related test below before changing a test; this is static advisory evidence only`, or `look at the reason below and the existing tests before adding a test` when the finding is a missing path that leads ahead of a gap (#21212). The static boundary for the first form is the report's opening line and the digest's `Static exposure:` field. |
| `no_actionable_gap` | Only `exposed` visible findings were selected; the output is not runtime proof or test adequacy. The human lines split this state in two (#14080). When the shared check verification verdict is complete (the decision behind the agent format's `verify=complete`), no finding is suppressed or withheld, and every finding is `exposed`, they read `State: no test gap found` and `Safe next action: none needed; tests appear to notice every changed behavior ripr checked. This is a static reading of the code, not a test run`. Otherwise the state reads `no gap selected for repair` (a run whose only findings are removed lines reads `every finding left is on removed code, so ripr suggests no new test`; see Removed-code-only runs, whose action line asks the user to check the removal instead); when some finding left is not a removed line, the action line says none is needed for this change, counts the other findings that did not read as noticed, and ends with the same static-reading sentence. |
| `preview_limited` | The selected finding is from a preview-language adapter; evidence is advisory until the preview contract explicitly promotes it. |
| `static_limited` | The selected finding is no-path (unless it leads ahead of a gap, #21212, "Which gap leads"), unknown, or carries a producer-owned typed static limitation. A typed limitation remains authoritative even when the retained classification is `reachable_unrevealed` or `weakly_exposed`; inspect the named limitation before treating it as repair-ready. When a selected `no_static_path` finding has no typed limitation, review the unresolved static path and existing tests instead. The finding classification does not change. The human action line follows the `top_gap` rule: the digest's own `Next step` line is printed directly under `State:` (#20589); without one, the line is `Safe next action: look at the reason below before adding a test` (or `… at the reason below and the existing tests …` for a `no_static_path` finding with no typed limitation). |
| `missing_scope` | The run produced no findings because no analysis scope was provided. This empty output is not an all-clear. |

The `preview_limited` safe next action distinguishes repair-packet
completeness, with the shared repair-packet validator as the only authority:

- When the selected preview finding projects a complete repair packet, the
  action states that the packet is complete but remains advisory and must be
  verified independently before acting.
- When the packet is blocked but no actionability fields are missing and the
  finding carries a structured static-limit kind, the action names the real
  blocker: a named analysis limit, not a missing field, holds the packet, and
  the operator follows the Next step by hand, then reruns `ripr check`
  (#17401). For TypeScript and JavaScript limits raised from the changed
  production code (`dynamic_dispatch`, `metaprogramming`,
  `decorator_indirection`, `missing_import_graph`) the line instead says a
  test change will not clear the limit (#17693), and the Next step is the
  limit's `next_step_for_language` guidance; other limits use their shared
  user-facing guidance.
  Without a structured static-limit kind the finding falls through to the
  exposed and closed-packet rules below.
- When that limit is `dynamic_dispatch`, `metaprogramming`,
  `missing_import_graph` or `decorator_indirection` on a TypeScript or
  JavaScript finding, the adapter raised it from the changed production line or
  the owner's own decorator, so no test change clears it (#17693). The action
  says so and asks for a hand check instead of a rerun; the `Static limitation`
  `Next:` line (`StaticLimitKind::next_step_for_language`) and the
  `no repair start offered` line say the same and never tell the reader to add
  a test. Rust, Python and Perl wording is unchanged.
- An `exposed` preview finding says there is no repair to make and must be
  verified independently, in every preview language (#4216).
- Otherwise, when `preview_actionability_for` projects a packet the shared
  validator kept closed (TypeScript and JavaScript today), the action is
  terminal (#4216): it quotes `preview_actionability_for`'s
  `why_not_actionable` (in most closed-packet cases the validator never ran;
  the part after `validator: ` when present, without a leading
  `is not agent-packet eligible: `, so the specific cause and its remedy
  survive the budget;
  collapsed to one line and bounded to the digest line budget), states that
  `ripr pilot`, `ripr agent repair` and `ripr first-pr` will not route the
  finding, and names the manual step before rerunning `ripr check`: add a test
  that calls the code when no test reaches it (`no_static_path`); check by hand
  whether a test observes the change for an unknown class (`static_unknown`,
  `infection_unknown`, `propagation_unknown`, for example a Bun-bridge
  visibility limit). A `weakly_exposed` finding that is weak because ripr
  could not follow an existing check asks for the same hand check, and for a
  test only if none observes the change (#20570): a TypeScript strong oracle
  it could not tie to the changed line, an assertion whose expected value it
  could not read, or Python tests that reach the change only through helper
  calls. For the TypeScript cases `Why weak:` says ripr could not tell whether
  the test would notice the change, never that the test does not observe it.
  Class, counts, severity and routing are unchanged. Otherwise the step is to
  add or strengthen a test by hand. The routing
  and manual-step parts are never truncated. The renderer only reads
  readiness; it never decides it. When the Next step of a TypeScript or JavaScript
  `no_static_path` finding asks for inspection of existing test calls first,
  the `no repair start offered` line under it names that same step (and a new
  test only when none observes the change) instead of summarising it as adding
  or strengthening a test. A `no_static_path` finding whose Next step names
  another action, such as a method or module-initializer owner, keeps the
  general line (#18347).
- A preview finding with no projected actionability (for example Perl, whose
  production findings do not yet carry the projected actionability evidence)
  keeps the generic line directing the operator to complete the missing
  repair-packet fields.
- Python has no structured repair-packet projection; the Python repair card
  (`output/python_repair_card.rs`) is the authority on whether a Python
  finding carries a repair route (#4216). An `exposed` finding says there is
  no repair to make. A finding with a card points at its suggested test and
  verify command. A finding without a card is terminal: the action names why
  no card exists (a named static limitation, no Python test reaching the
  code, or no concrete missing discriminator), states that `ripr pilot`,
  `ripr agent repair` and `ripr first-pr` will not route it, and names the
  manual step before rerunning `ripr check`. It never asks the operator to
  complete fields they cannot supply.
- Every preview action line that says no repair starts gives its instruction
  first (#20589): what to do, `then rerun ripr check`, then `No repair is
  started for this finding`, the reason, and the commands that will not route
  it. When a Python `no_static_path` finding's `Next step` is the producer's
  "no statically linked test calls" instruction, the action line carries its
  owner and assertion kind and the digest does not print that `Next step`
  again. JSON, SARIF, `human-full` and the gap ledger keep their text.
- When the action line already says that `ripr first-pr` will not route the
  finding and gives the reason, the `Next:` block prints `no repair start
  offered: see the Safe next action above for why and what to do` instead of
  the same reason again (#20589). A refusal with any reason the action line
  does not give keeps its full text.
- A preview `Next step` ends with its instruction. The producer's closing "no
  actionable repair packet is emitted", alone or "until verify, receipt, and
  edit-boundary fields are available", is not printed here, because the screen
  already says that no repair starts (#20589). A closing clause that names
  another cause, or a sentence of its own, stays, and `human-full`, JSON and
  SARIF print the whole text.

- A selected Rust finding in a changed file that does not parse asks for
  `cargo check` before a test (#23085). The line under `State:` is then `Next
  step: run ...: ripr's parser reports a syntax error in <file>. (...)`,
  for `top_gap` and `static_limited` alike, and the digest's own step is not
  printed. It says what to do when `cargo check` passes too, because valid
  syntax of an older edition or a newer compiler is refused as well. `ripr
  repair` refuses with the same step when the only changed Rust lines are in
  such a file. A file declined for its nesting or because it is not UTF-8 keeps
  its own text. The finding, its class, JSON and SARIF are unchanged.

### Exhaustive human output

`ripr check --format human-full` and the `text-full` alias render an exhaustive
per-finding evidence report. This format is diff-scoped like `human` and
is not a repo-scoped format. The navigation-aware CLI may define identical
evidence and guidance once in a `Shared evidence and guidance` catalogue,
labelled with every using finding ordinal. Each finding retains its complete
changed fragments, identity, classification, confidence, currentness,
discriminator and private evidence, with explicit ordered references for shared
content. Shared CLI blocks use compact section spacing; only empty separators
are removed, never a content line. Consecutive references preserve evidence
order and repeated entries.
No finding or evidence fact is removed to shorten the report (#7394).

One presentation exception applies to a `no_static_path` finding: its Weakness
list omits the three generic `missing` entries ("No static test path reaches
the changed owner", "No relevant oracle was detected", "No strong
discriminator was detected") while the matching Evidence stage (reach,
observation, discriminator) reads `no`, because the Evidence block already
states the same fact. A distinct entry, such as a missing boundary input, and
any entry whose stage is not `no` stay. The finding's JSON `missing` list is
unchanged. The default digest skips the same restated entries when it names its one
`Missing discriminator` entry, and labels a `Typed static limitation (...)`
entry as an `Analyzer limit`, so it never presents an analyzer limit as a test
gap or names an entry the exhaustive form dropped as a restatement (#9033).

Sharing requires established identical full source ownership, source file,
language/status/owner kind, currentness and raw test context/counts. An evidence
entry additionally retains exact producer facts, including stage confidence,
raw oracle and context-dependent miss provenance; equal display captions alone
are insufficient. Distinct reconciled guidance stays local. Suppressed findings
cannot donate shared content. Existing evidence-window disclosures stay local.
When a visible finding contains multiline literal content, the CLI keeps the
complete unshared layout so source text and whitespace cannot collide with
catalogue/reference structure. Without CLI navigation, the public library preserves the previous complete
per-finding report bytes, including repeated evidence and guidance; only the
blank line before a trailing `Note:` follows the one-blank-line rule above
(#14318).

When `ripr check` renders `human-full` itself, each rendered finding ends with
a `Drill in:` block holding the same `ripr explain` / `ripr context --at`
commands the bounded digest prints for its top finding (#4379). The digest
sends readers to `human-full` for full evidence, so that rerun must not lose
the only runnable next commands. Library renders without CLI navigation omit
the block.

The bounded digest's top-finding drill-down also names the repair-route
omission instead of leaving it silent (#8729): when the producer-owned gate
computes a refusal — no canonical gap to bind, an unreadable authority, a
seam-limit-truncated candidate set, zero or several binding seams, or an
ineligible seam — the drill-down prints one advisory line of the shape
`no repair start offered: <state>; <recovery>`. Where the gate can
still answer, the recovery is ``run `ripr repair <item> --root <root>` for the
full gate's answer``. A refusal whose gate answer would only repeat it names
its own recovery instead (#9244): a finding with no canonical gap says there
is no gap to start a repair from and sends the reader to the Next step above
(it makes no claim about missing discriminators, which other languages can
name without a Rust canonical gap), except a TypeScript or JavaScript preview
finding whose repair packet is blocked by an unresolved expected value or a
moved assertion selection, which says ripr has no complete repair packet for the
finding and names that cause in plain words (#10682, the section below); an unreadable config names `ripr.toml` and
the `ripr check` rerun; a finding no seam binds to says ripr found no seam in
its file to bind it to and sends the reader to the Next step above; a finding
whose changed line holds several same-kind seams, none more specific than the
others (one per comparison in `a < b && c == d`), says the changed line holds
N spots, names up to three of them (`and N more` beyond that), says ripr will not
pick one, and sends the reader to the Next step above, instead of claiming no
spot could be tied to the line (#15157). When the test advice above names
one changed comparison, the refusal explains that multiple spots still
share the line and points to that test (#22054). A finding whose
changed line moved a limit (`total >= 100` to `total >= 200`) gets no start
when a test at the new limit would not tell the two versions apart, because
`ripr repair` reads only the new line and would ask for that limit: the refusal
names both values and says which one to test, or says that no input can tell the
versions apart (#22981). An input where both branches return the same value is
never named. An edit of the operator alone, and a move whose new limit does tell
the versions apart (`total >= 100` to `total > 200`), keep the start. Several binding seams
say `ripr repair` needs the ID of
the chosen seam without promising a listing; a repair route that is not ready
says ripr cannot build a repair packet for the finding yet, lists the
producer-owned missing evidence in plain words (an `incomplete evidence stage: <stage>` code reads as the test evidence that stage still needs, #11025; or says the static evidence is not complete
enough to name a safe test target when the list is empty; when the
finding is a weakly exposed predicate whose infection stage detected a related
test input at the changed boundary, whose own credited oracle is a weak one
(the discriminator stage reports only a weak oracle, no related row credits a
strong or medium oracle, and no stop reason applies), and which carries the
matching boundary-observed Next step, the missing boundary-value item is
replaced by a sentence saying a related test already reaches the changed
boundary input but ripr grades its assertion as a weak check (true for a loose
check and for an exact comparison written in a form ripr grades relational); a pairing, refused or unverified-observation
limitation keeps the generic wording, #10622; that Next step is emitted only
when one related test both supplied an observed boundary value and holds a
weak oracle, so a boundary input and a weak check that sit in different tests
keep the generic wording, #10671; that test's weak row must be among the
listed related-test rows, at most eight, so a supplying test that falls past
that cap also keeps the generic wording even though it holds a weak oracle,
because the step would speak of an assertion no output lists), and sends the
reader
to the Next step above and the `ripr check` rerun, carrying the refusal kind
and missing list as typed fields rather than parsing the reason text (the
shared `repair route not ready` label that `ripr repair`, `ripr continue` and
the MCP detail print is unchanged); other ineligible refusals keep their
reason and gate pointer; a classification failure says the
gate may print the underlying error. A static-limited finding never gets the runnable
repair line (its limitation guidance is authoritative on the same screen),
but a refusal the pipeline did compute is still named there, so "the gate
refused this seam" cannot read as "analysis could not decide". A run with no
selected finding prints nothing. The refusal vocabulary is producer-owned and
JSON fields are unchanged; this is additive human output only.

The same honesty rule bounds the no-eligible reason list on the repair start
refusal (#8728): the list renders at most three distinct reasons, and when the
inventory's distinct-reason total exceeds the list, the message discloses the
remainder (`and N more`) plus the per-seam detail route (`ripr pilot`), so a
bounded list never presents three reasons as the whole story. The total
counts distinct reasons across the whole inventory, not one per seam.

A canonical-shape probe's `after` is often its parser shape, which is narrower
than the changed line (`string.len() >= MAX`). In that case the producer cuts
`before` to the same span of the old line (`string.len() > MAX`), so the
`Changed` block does not set a whole old line (`if string.len() > MAX {`)
against one expression (#6995, widened to every canonical-shape family by
#5312). The cut is made only when the edit falls inside the shape. A match
arm whose head changed (`x if x <= 10 =>` from `x if x < 10 => panic!(..)`)
is cut the same way to its old head (#7020). An arm whose body changed keeps
the whole old arm, because the edit falls outside the head shape and the arm
consumers parse the old body. An old line with a second `=>` (two arms on one
line, or a nested match in the body) is never cut: arm selection cannot tell
which arm changed there and keeps that arm's selection unknown. A changed
`match` scrutinee is cut the same way (`match kind` rather than
`match kind {`). Otherwise `before` keeps the whole old line. Classifiers
rebuild the old owner from `before`, so the producer never cuts it when the
edit reaches past the shape. When a predicate's block body changed too
(`if total >= 100 { total - 10 }` to `if total > 200 { total - 25 }`), the
human `Changed` block prints the whole old line and the new condition, with a
note that the after side is the condition only and where the new line is
(#15420), the same way a head-only match arm row does (#9244). For a Rust
finding, the probe producer reads the old condition from the old and new
lines together and carries it as `probe.before_condition`: the new line's one
`if`/`while` head must hold the changed predicate as its condition, and the
old line must have exactly one head with a plain condition. An
`old condition:` row under `before:` then prints the old condition
(`total >= 100`), so both sides can be read at one granularity. No row is
printed when that pairing is not established: a second head anywhere on
either line (also one nested in a call argument), an `if let` or `while let`,
a match guard, a block expression inside the condition, a comparison or
boolean operator outside the condition, a changed predicate that is not the
new head's condition (a comparison the branch body gained), an old condition
equal to the new one (only the branch bodies changed), or an old condition
that does not start with the identifier the new one starts with. Display
surfaces read the carried value and derive nothing from `before` themselves.
The same `before` reaches the MCP `changed_behavior.before` field and the
diagnostic witness (`ripr context`, LSP diagnostic data), unchanged; both add
the old condition as an optional `before_condition` field under the same
rule. `ripr check --format json` never serializes `probe.before` or
`probe.before_condition`, so it is unchanged.

### Terminal safety

Repository text (assertion source, test names, observed values, paths) reaches
the human reports verbatim. Every human report printed to a terminal (`check`
default and `--format human-full`, `explain`, the human `ripr diff` report and
the `ripr pilot` terminal summary) passes through one final escape:
control characters other than newline and tab, and the bidi
formatting characters (U+061C, U+200E/F, U+202A-E, U+2066-9), print as `\u{XX}`.
A repository therefore cannot clear the screen, retitle the window, overwrite a
line with a bare carriage return, or reorder displayed text. The escape changes
no classification, count or selection. Machine formats keep the raw value and
escape it with their own encoders.

Repository text can also carry a real newline, such as a multi-line string
literal in a changed expression or an observed value. A line of such text that
starts with `::` after its leading whitespace would read as a GitHub Actions
workflow command in a CI log (a forged annotation, `::add-mask::`, or
`::stop-commands::` that silences later annotations), and the runner trims
leading whitespace before it matches, so indentation is no defense. The same
final escape therefore spells the first `:` of every such line as `\u{3a}`
(#17467). No line ripr writes itself starts with `::`, so only repository text
changes, and it stays visible. The GitHub workflow annotation encoders apply the
character escape alone to their data, so their own `::warning`/`::notice` lines
are unchanged.

The same escape covers the other terminal-bound text: the GitHub workflow
annotation encoders (`--format github`), the command-failure line on stderr
(`CommandError` display), and every library `eprintln!`, which a
crate-level shadow (`stderr_guard`) routes through the same escape so a new
warning is safe by default. The progress sink writes to the stderr handle
directly and prints fixed stage text only. A printed drill-in command is the exception to "escaped
text": a control or bidi character in a command argument is spelled as an adjacent
POSIX `"$(printf '\ooo')"` segment (one octal escape per UTF-8 byte), so the line carries no raw control byte and still names the
same argument when pasted. The PowerShell variant rebuilds each such argument
as one parenthesized string expression (`('' + 'run' + [char]0x1b + ...)`) so
it also carries no raw control byte. A control argument in program position or
as a redirect target, and any segment the translation cannot rebuild exactly,
withholds the PowerShell variant.

### Repo-scope warnings

When a repo-scoped check format is combined with `--base` or `--diff`, the CLI
emits this warning on stderr before rendering:

```text
ripr: format <format> is repo-scoped; --base/--diff does not bound it.
Use --format json for diff-scoped findings, or --format repo-exposure-summary-json for a bounded repo summary.
```

The warning does not change format behavior or exit status. It prevents a user
from reading `--base` or `--diff` as a size bound for repo-scoped formats.

### `first-pr --check` missing-packet recovery

`ripr first-pr --check` validates an existing start-here packet. It does not
create one. If the expected packet is missing, the error names validate-only
mode, prints the missing path, and shows a create-and-validate command using
the same root, head, check-output, out-dir, and explicit base and gap-ledger
inputs where present. The recovery is printed before an omitted base is
resolved, so a checkout with no resolvable default branch still gets it
(#4285). An omitted `--base` stays omitted when the default branch resolves,
because the write run resolves it the same way; when nothing resolves, the
command carries `--base <ref>` followed by the resolution error, so the
suggested write cannot fail on the same missing base.

### Plain wording for an unconfirmed observation (#9244)

The producer's `observation` and `discriminator` stage summaries carry the
machine marker `observation_unverified`. Both human evidence routes, the
per-finding lines (the single-finding blocks of bounded and `human-full`
output, and `ripr explain`) and the grouped rows of the shared multi-finding
catalogue, remove only the producer-appended marker, at the fixed
position each producer emits it: the trailing ` (observation_unverified)`
suffix, the Python adapter's fixed `(observation_unverified).` sentence forms,
and the TypeScript adapter's exact strong-oracle-no-flow summary (whose token
reads "the observation is unconfirmed"). The words before the marker
("Discriminator unconfirmed: no assertion text references this probe's changed
expression") already say it in prose. No substring or token scanning is done,
so source text a summary embeds (identifiers, quoted literals, backticks of
any parity) is never modified. The JSON stage summaries and the shared
discriminator evidence line keep the marker unchanged, because downstream
consumers key on it. With two or more owner-bearing findings, `human-full`
renders every evidence row through the shared catalogue; those rows apply the
same rewrite as the per-finding lines. The TypeScript controls run the built
binary on the boundary-gap shape with the token as a parameter name and as part
of a longer identifier; the Python controls
run it on the error-path shape with the raised message as an unpaired-backtick
string and as the bare token. All require the producer's `missing proof`
expression to print unchanged in the human Evidence row.


The human Weakness list (`weakness_lines`, shown by `human-full`) applies the
same anchored rewrite to the structured `missing` entries, so the Python
adapter's reason text prints without the producer marker while the JSON
`missing` strings keep it (#9929). The digest's "Missing discriminator" line
prints the raw `missing` text truncated at 180 characters and is not rewritten;
the marker sits past that window for the current producer forms. This item does
not rewrite pilot output or the agent packet routes, which remain tracked in
#9929.

The LSP hover (finding hover, line hover and classified-seam hover) is prose for
a person and applies the same anchored rewrite to its stage lines, the
discriminator line's related-oracle summary, its Weakness list, and the seam
hover's Strong/Weak evidence lists and missing-discriminator reasons; the
structured finding and JSON keep the machine value (#9929).

### Next step for an unmapped infection input (#9244)

For an `infection_unknown` finding whose related-test inputs ripr cannot map to
the changed operand, the Next step text states a concrete action: open the
related test, check whether it reaches the changed code and inspect other
existing tests. Trace their inputs through the local or computed operand
(including default and empty cases) to see which side of the changed condition
they exercise, then name an input that would exercise the other side. That
condition wording applies only to a predicate probe: a match-arm probe asks which
arm each input selects and to name an input that selects the changed arm, and
a call-deletion or side-effect probe asks whether the call runs and what it does
or changes that a test could observe (the call may return nothing) and to name an
input for which that observable effect would differ, and every other family (a
scalar return value, an error variant, a field) asks what the changed expression
produces for each input and to name an input for which the original and changed
code would differ, never the "other side" of a condition that is not there. It does not
restate that the classification is unknown as the instruction, and it keeps the
existing statement that `ripr.toml` has no fixture/builder value mappings and
the instruction to add or strengthen a test only when the inspection finds a
gap. The wording is static guidance only; it does not claim a runtime outcome.
The assertion-shaped owner reframing (RIPR-SPEC-0133) is unchanged.

### Match-arm after row names a head-only text (#9244)

A match-arm probe keeps the parser's arm head (`Tier::Pro =>`) as its `after`
text while its `before` can be the whole old arm (`Tier::Pro => seats * 20 + 5,`).
When the human `Changed` block would print a head-only `after:` beside a
`before:` that carries an arm body, and the head text is identical on both
sides, it adds one continuation row stating that the row is the arm head only
and naming the `file:line` at which to open the arm to read its new body. That
line is the probe's head line, not a body coordinate. Arrows are located on the
comment- and string-masked text, so `"a=>b" =>` and `0 /* => */ =>` are one
head. A changed head prints no note: the producer joins the old body into
`before` for a multiline head, so a pattern-only edit and a pattern-and-body edit
cannot be told apart from the probe. A complete after arm, a nested arrow and
every other probe family print no note either. The probe fields and every
machine output are unchanged; the note is static guidance only and claims no
runtime outcome.

Body presence includes a string or character literal even without a trailing
comma. Comment-only text, including the producer's `/* old body unread */`
placeholder, does not establish a body. A complete literal `after:` body is
not a head-only row and prints no note.

### Plain wording for a TypeScript/JavaScript advisory-only finding (#10682)

A TypeScript or JavaScript preview finding that stays advisory-only names its
real blocker in plain words on the bounded check screen, without raising or
lowering any gate:

1. An unresolved expected value (the `typescript_dynamic_assertion_unresolved`
   named limitation, RIPR-SPEC-0085 §PR5) leads the `Safe next action` with the
   test `file:line` and the matcher, says ripr cannot tell whether that test
   covers the change because the expected value is a variable or computed value
   rather than a literal, and says what to do (use a literal expected value or
   check by hand). The limitation id stays in evidence only.
2. A moved assertion selection (RIPR-SPEC-0224) puts the cause into
   `why_not_actionable`: the named related test (`and N more`, with the verb
   agreeing in number) asserts a different kind of behavior than the change, so
   ripr cannot safely choose which test to edit.
3. In both cases the repair-route advisory reads `no repair start offered: ripr
   has no complete repair packet for this <language> finding (<cause>); ...`
   instead of the missing-seam sentence. A TypeScript or JavaScript finding with
   any other cause keeps the existing advisory.
4. The sentence ends with the recovery its `Next step` names. A finding that
   reads `static_unknown` with no structured static limit has a `Next step`
   asking for a hand check (reach through a caller, an unresolved callback, a
   test registered under a condition or loop that may never run), so the line
   says whether a test notices the change is not established and asks for that
   hand check before a test is added or strengthened (#19440). A
   production-side limit keeps its own ending (#17693), a finding whose calls
   skip the changed input still asks for that missing input, and every other
   TypeScript or JavaScript finding keeps `add or strengthen the test by hand
   as the Next step above says`.

The wording reads existing evidence only. Readiness, `actionability_category`,
`repair_packet_ready`, the shared validator and every eligibility guard are
unchanged, and the lines claim no runtime outcome.

### Removed-code-only runs (#15335)

When no finding is selected and every omitted finding is a removed line
(`source_currentness: base_deleted`), the `State:` line reads `every finding
left is on removed code, so ripr suggests no new test` instead of `no gap
selected for repair`. It describes the findings left after suppression, not
the whole diff: a policy-suppressed finding on added code is not counted, so
the line does not claim the diff only removes code.

The `Safe next action` line says that the diff removes code, so ripr
suggests no new test, and what the user can still check: a test that appears
to check removed behavior may need updating, and removed behavior no test
checks deserves a manual look (#17401: the earlier wording read as "nothing to
check" on a deletion-only diff). It then gives the static evidence on the
removed code as class counts in the Summary line's plain words and order
(`appear noticed by tests`, `partly noticed`, `reached but not noticed`,
`no test path`, `unclear`), leaving out zero counts, and points to
`--format human-full` for the evidence on each removed line. That rerun
expands the same evidence; it does not settle an unclear class. It
does not say "before treating this run as actionable", which read as
"nothing to look at" for a removal that tests reach.

A Rust test can still call a function the diff deleted whole (#20827). Its
crate then no longer builds, so the `Safe next action` line names the function,
the test and the test's location instead, and each row on that function says
the same in place of its class words. The finding carries the sentence as its
first missing check, keeps its class, and drops the `no_changed_rust_line` stop
reason. This holds only for a free function whose every line is removed, when
the workspace was read whole, no function, re-export or added line has the name
any more, and the test's call or import starts at a workspace crate, `crate`,
`super` or `self`. A method or associated function (`Config::default()`), a
name the test binds itself, a prelude function that a glob import had hidden, a
comment and a string do not count. Nothing is named when an item macro is given
the name or a file uses `include!`, since either may define it.

Under that line the run lists what was removed (#15617). A
`Removed code (static evidence on the old lines, not a test result):` heading
is followed by one row per finding on a removed line: its file and line, the code
that stood there in a code span, the finding kind as `(kind: predicate)` so two
findings on one line stay distinct, and what the class says about the old line
(`a related test appears to check this behavior`, `linked to a test, with only
weak evidence of a check`, `linked to a test, with no apparent check`, `no test path
was found`, or `ripr could not tell whether a test checks it (analysis limited,
not a verdict)`). At most three rows are listed; identical rows print once,
and a final `N more: rerun with --format human-full` row counts the rest
(the Hidden list is bounded too, so it is not named as holding them). The
line is the old-file line, printed as `(old line N)`, when the finding carries
`base_line` (#15335, RIPR-SPEC-0151), so each removed statement of a
multi-line removal has its own line. A finding without `base_line` prints its
current-file position as `(current line N)`; a row never shows a projected
position as an old line. The rows
restate classes the findings already carry. They select nothing for repair
and add no verdict.

Any other no-selection mix (a moved or renamed line, unresolved currentness,
or a mix of those) keeps the earlier wording on both lines. The State id
(`no_actionable_gap`), the Hidden list, the counts, repair routing and every
machine format are unchanged; the line and the rows claim no runtime outcome.

## Non-Claims

- Bounded human output is not runtime mutation evidence.
- `human-full` is not a schema change and does not add gate authority.
- Repo-scope warnings do not bound repo-scoped formats; they only disclose the
  scope mismatch.
- `first-pr --check` recovery text does not run analysis or write artifacts.

## Non-Goals

- Analyzer classification changes.
- Runtime mutation testing.
- Generated tests or source edits.
- JSON schema changes.
- SARIF, GitHub annotation, badge, or repo-exposure shape changes.
- CI blocking policy changes.

## Required Evidence

- Unit tests for bounded human selection, omitted count, no-scope
  `missing_scope`, preview-limited state, stable-gap-over-preview ranking,
  all-suppressed policy output, and `human-full` preservation.
- Unit tests for the digest discriminator label (`Discriminator (observed,
  advisory)` for `exposed` findings with an observation rationale; `Missing
  discriminator` otherwise) and for both `preview_limited` safe-next-action
  arms (complete-but-advisory packet versus missing packet fields).
- Tests for the held repair start (#8738): the default check screen does not
  list `ripr repair <seam>` as a bare runnable action when the selected
  edit target (an existing test target or a producer-proposed inline file)
  is a production Rust file whose worktree or index copy differs from HEAD;
  it prints one `Repair start (needs a committed ...)` line stating the
  commit-or-stash requirement, naming the test route only when a stub is
  rendered. The predicate is the edit cage's own committed-file law, deferring
  (no hold) when it cannot be established.
- Tests for the return-value repair start (#10701): a weak
  assertion on a changed return value or error variant, with a direct owner
  call and an editable test target, prints one `ripr repair <id>` start; a
  lone equality pin (`assert!(f(x) == lit)`, the terminal Err-return guard), a
  strong exact assertion, a statically contradicted assertion, a function-value
  or executor-helper reach, a changed struct literal, a related `#[ignore]` or
  `#[should_panic]` test, a returned type that may have a non-plain `Drop`
  (read through `Self`, `use .. as` and `use Type::{self as Name}` renames, and
  the fields of every workspace struct, enum or union of that name; an
  unresolved type alias, a return type naming a generic parameter of the
  function or of a preceding `impl` or `trait` header, `Self` in a generic
  `impl`, an `impl Trait` or `dyn Trait` return, or a workspace with a macro,
  `extern crate` or outside-crate item also withholds), a test that
  pins the owner call, or a local bound from it through `let` or a tuple
  destructure, with `==`, `.eq(`, `!(.. != ..)` or a closed `>= .. && .. <=`
  range, an exact error-variant assertion that names a different variant (whole
  identifier match), a test that only discards the result, and a test with no
  direct owner call stay refused
  with one plain-language reason and the manual `ripr agent stub` route
  (`crates/ripr/tests/return_value_repair_start.rs`). Not recognized as pins,
  so they still start: a bool local (`let ok = v == 6; assert!(ok)`), an open
  range (`v > 5 && v < 7`) and `(6..=6).contains(&v)`. The `Drop` read does
  not follow a lowercase type name or an implementor behind a trait object;
  the latter withholds only through the `dyn`/`impl` rule. A trait default
  method with `where Self: Sized` also withholds (an over-withhold).
  An assertion observes the owner only through a bare call (free owner), a
  method call (method owner), or a path-qualified call whose qualifier
  resolves to the owner (its crate, module path or self type; a same-named
  function, type or primitive elsewhere, or an unreadable qualifier, does not),
  and a later `let` rebinding of a bound name drops it.
  Known limits (#10948): method receiver types, scoped `let` shadowing,
  non-indexed rival types, and `Self::`, `<W as T>::`, turbofish and `use .. as`
  type spellings are not resolved (the last over-withhold); a bare call of a
  name the test file defines itself never counts.
- Tests for the match-arm repair start (#11111 burn-down): a changed match arm
  passes the same gates as the return value above, and additionally needs the
  related test's owner call to be direct under `check`'s own relation rules,
  with the owner's impl type (and trait) declared exactly once and never
  renamed or aliased, and a free-function owner the only free function of
  its name in the workspace. The owner's whole body must be one top-level
  `match <parameter> { .. }` on a bare parameter; the changed arm's pattern is
  a single plain string, char or integer literal, and every earlier arm is a
  plain literal (or `|` of literals) with no guard, binding or wildcard. One
  related test must satisfy every gate at once: it calls the owner directly,
  passes the arm's literal verbatim as that parameter's own argument, and its
  assertion observes the owner's result. The literal and the observed result
  must come from the same call, read by an allowlist of test shapes: the
  owner's name appears exactly once in the test body (and no credited helper
  also calls it); that call is the whole right side of a top-level
  `let name = ..;` or sits in the condition operands of a top-level
  `assert!`, `assert_eq!` or `assert_ne!` statement (never its
  failure-message arguments, and never `debug_assert!`), with only plain
  operand text around it (no closure, block, branch, short-circuit, `?` or
  macro call, however spaced: `name ! (..)` counts), and only while no
  file rebinds `assert`, `assert_eq` or `assert_ne`; every argument is one simple token (a literal, a name, a field or a
  path, optionally borrowed); the owner's own parameter list is read only
  when the function itself declares no generic parameters and every
  parameter is `name: Type` with a plain type (no generic type, tuple
  or pattern that could hold commas); a `self` method is reached only as
  `value.method(..)` so its arguments line up with its parameters; the body
  holds no attribute; and no other top-level statement holds `?` or an
  early-exit word (`return`, `break`, `continue`, `else`, `loop`, `panic`,
  `unreachable`, `todo`, `unimplemented`, `exit`). A literal and an assertion
  split across two tests or two calls, a call inside a branch, `match` or
  closure, a same-named call on another receiver, a path-qualified
  `Type::method(receiver, ..)` call, a closure or generic argument, a
  `#[cfg]`-gated assertion, a call only in an assertion message, an earlier
  `return`, a local bound to the literal (rebound, reassigned or not), a
  literal in another argument or only in a builder that never reaches the
  owner, a derived scrutinee, a nested arm, an arm after a guard arm, and an
  arm whose literal an earlier arm already names (alone, in a `|`
  alternation, or as the same integer spelled differently) all stay refused.
  The arm reader masks comments and strings, so a quote in a comment cannot
  hide an earlier arm. A later reassignment of the bound result and sharing
  this reading with the check-side arm selection are not yet covered (#11515). A test on a sibling arm, a discarded result,
  an exact arm assertion, and a receiver bound to a test-module shadow type or
  a type declared twice stay refused; a weak assertion on a sibling struct
  field is still not a struct-field start
  (`crates/ripr/tests/return_value_repair_start.rs`).
- Format parsing tests for `human-full` and `text-full`.
- CLI unit tests for repo-scope warnings with `--base` and `--diff`, and no
  warning for diff-scoped JSON.
- First-pr recovery tests for missing start-here packets.
- Evidence-promotion fixture checks use `expected/human-full.txt` for
  exhaustive human projection assertions while `expected/human.txt` stays the
  bounded default output.
- Output-contract, static-language, traceability, and check-pr gates.

### Agent related-test selection (#13603)

The `tK` row an agent opens first is the contributing related test with the
strongest relation confidence (the same `RelationConfidence` rank `ripr context`
orders by), with oracle strength breaking ties. A direct owner caller is named
ahead of a same-file neighbor even when the neighbor holds a stronger oracle,
because the caller is the test an agent edits to grip the changed value. A
`done=` line keeps oracle strength first: it names the test that notices the
change, never a smoke-only caller. Rows without a recorded relation rank as
`Opaque`, so their order falls back to oracle strength.

### Identical agent gap rows fold (#14338)

`check --format agent` prints one gap row for findings whose records would
print identically apart from `id=`: class, `FILE:LINE`, changed expression,
`missing=`, the strongest related test's whole `tK=` line and the `stages=`
row, compared unclipped and over every missing discriminator's value,
shape, flow sink and drafted boundary call (the explanatory prose counts
only when no discriminator is named). The first
finding in triage order keeps the row, so the top gap and
`next=` do not move. `gaps=` counts rows (tests to write) and `folded_gaps=`
the extra findings. Any printed difference keeps the rows apart. Folding is
display-only: the folded findings stay gaps for `limits=` and `stop=`, count
in `verify=`, and stay listed in `--format json`.

A `predicate` gap on one struct-literal field initializer also folds into
the `field_construction` gap for that initializer (#14713). The field
probe's expression is `<field>: <value>` and the predicate's is `<value>`.
Both must have the same class, `FILE:LINE`, strongest related test (file,
line, name, oracle kind and oracle, though not its `miss=` wording, which
differs between the two families for one assertion) and `stages=` row, and
the predicate must name no missing discriminator of its own, and every
`missing` line the predicate carries must also be on the field row. A
predicate-only line, such as the boundary-input, pairing or mask advice,
keeps the predicate row. The field row names the value to assert and is
kept wherever it ranks; `next=` names the first printed row. The fold says
only that the predicate row would repeat the field row, not that a test of
the field settles the predicate.

### Unreferenced owners are agent gaps (#14820)

A test-side gap in `check --format agent` (and the `open=` predicate of
`explain --format agent`) is a weakly exposed or reachable-unrevealed finding,
or a `no_static_path` finding for which `Finding::is_unreferenced_no_static_path`
holds: candidate-current, no named `static_limit_kind`, reach `no`, and a reach
summary ending with the RIPR-SPEC-0219 `(unreferenced in workspace)` marker.
The producer sets that marker only when the whole workspace is indexed, the
owner is not an entry point, and its name appears nowhere outside its own
definition. That whole-word naming scan is the evidence: no test in the
workspace runs the changed code, so the repair (write a test that calls it)
needs no further analysis. The scan cannot see names built by macros such as
`paste!` or callers outside the workspace; for those the advice still holds
for this workspace's tests. Such a finding counts in `gaps=`, its row prints
``missing=no test calls `<owner>`; assert its exact result in a new test``
when no missing discriminator is named, and it suppresses the all-limited
`stop=`, and gap rows fold on that printed hint. The verdict corpus already
scores the same shape as a gap. Since #14919 the human check triage and the
JSON canonical next action read the same predicate: `triage::is_static_limited`
is false for such a finding, so `Start here` selects it with
`State: a test gap to inspect or repair`, it leads the other gaps as an
unexplained missing path (#21212), and the
JSON `canonical_next_action` stops on `top_gap` instead of `static_limited`.
Every other `no_static_path`, unknown or static-limited finding stays
a fail-closed limit: an owner some code calls on a path ripr cannot trace may
already be tested, so reading it as a gap would be a wrong actionable signal.

### `explain --format agent` (#12104)

`ripr explain <finding> --format agent` prints the selected finding in the
`check --format agent` line style: one record, its strongest related test, at
most one `limit=` line, `owner=` and `before=` lines when the producer recorded
them (plus a `seen=` line of observed test inputs when `next=` is omitted), exactly one terminal line, and a scope-bound `next=ripr context ...`
command. `next=` is omitted only for an `open=` test-side gap that names no
concrete missing discriminator and has at most four related tests, all
retained by the producer. Those tests are then all listed as `tK=` rows, so
the packet restates the record (#14298, #18836). Past four tests, or when the
producer's display limit cut any, only the headline test is listed and
`next=` stays. The terminal states are:

- `open=` only for a candidate-current, unsuppressed test-side gap (or a
  reach-only limit that still carries a weak related test), using the same
  predicates as `check --format agent`;
- `done=` only for a candidate-current, unsuppressed `exposed` finding that is
  not limited. A preview-language (Python/TypeScript) exposed finding takes
  `done=` with the preview advisory qualifier, on this surface and as the
  `check --format agent` terminal when it is the selected finding without a
  repair start (#13803);
- `open=a suggested test can be strengthened by hand (`place=`); ...` for a
  Python preview finding with a producer repair route (#17795, below) that
  no earlier rule opened;
- `stop=` for everything else. A base-deleted, moved or unresolved-subject
  finding (`Finding::is_candidate_actionable` false) never prints `open=` or
  `done=`; its `stop=` names the source currentness. A policy-suppressed finding
  prints a suppression `stop=`. A `--from` replay combined with
  `--suppression-policy` is refused for this format because the replay cannot
  apply the policy.

An `open=` record says what to write. When ripr read an assertion and refused
it, `not_credited=TEXT` names the assertion and the reason, the text human
output labels `Not credited`. A Rust record without a concrete discriminator
prints `advice=TEXT`, the hand-written test default `check` output describes
for the changed line's kind, on the same conditions. A TypeScript/JavaScript
record prints its `Missing check` text as `advice=`, unless ripr could not
follow the related tests: that text says what they miss. Neither line changes
the class or the terminal.

When every remaining finding of a `check --format agent` run is limited, the
selected finding is a static limit, and
some but not all of them carry one unresolved-edge guidance, the terminal
`stop=` states the guidance the largest group shares, prefixed with how many
carry it (`stop=<n> of <m> remaining findings share one analyzer limit: ...`), then counts
the findings that name another untraced helper path and the others, which it
says only do not share the cause, and points at `--format json` for the list
(#20723). Only findings that carry unresolved-edge guidance are grouped; a
finding limited another way is counted among the others. A small group still
prints with its count, because the generic co-located-test line would
contradict a finding whose own step says tests through the public API cannot
close the limit. Under that counted line the members of that group print
ahead of the other limit rows, after any preview gap record (those that carry
a missing discriminator first), so the rows and the `next=` drill-in show the
cause the line states unless such a record leads. When all
carry the same guidance the line states it without a count. A computed-arm
limit joins no group and a selected one keeps its own line. The generic
"ripr cannot tell from reading the code" line prints when no limited finding
names an edge. The line never says a test reaches the change; it says which
path ripr could not trace and that the limit does not establish a missing
test. A selected finding ripr did not report as a gap, because it could not
follow an existing check, keeps its own step instead of the counted line.

A `check --format agent` explain drill-in retains `--format agent` for a
selected gap, a reach-limited open finding, or a stopped limited finding. It
uses the existing navigation command unchanged apart from that option, so the
selector, quoting and source scope survive. When an explicit suppression policy
was applied, these drill-ins retain the existing human command: the projection
does not distinguish live from artifact navigation, and artifact replay cannot
apply that policy. Context and other commands do not inherit the option (#13157).

### Explicit `--suppression-policy` on `check --format agent` (#13185)

The compact agent format admits explicit policy through the same check
application path as human, JSON and GitHub. Without a policy the bytes are
unchanged. When `CheckOutput.suppression` is present, one `policy=PATH|original=O|considered=C|suppressed=S` line follows the header and
reconciles counts: `original` is `findings.len()`, `suppressed` is the policy
match count, and `considered` is the unsuppressed/unwithheld finding count.
Optional `opt_out=W` names owner opt-out withholding that is not also
policy-suppressed. Up to five `suppressed=FINDING_ID|selector=SELECTOR`
preview lines and three `policy_warning=TEXT` lines may follow; additional
entries keep exact `+K more …` lines pointing at `--format json`. All-suppressed
output is always `stop=all findings are suppressed by policy` (or the mixed
opt-out wording), never `done=` or a clean no-analysis result. Incomplete,
empty and partial analysis outcomes keep their independent `analysis=` and
`stop=` semantics; a policy cannot upgrade them. Malformed or missing policy
files keep the existing native refusal envelope; saved-artifact replay with
`--from` and `--suppression-policy` stays refused for explain agent.

`--format json` is refused toward `ripr context`, which remains the JSON packet.
The format adds no verdict and claims no runtime outcome.

Like `check --format agent`, the agent format is silent on a non-terminal
stderr by default (`RIPR_PROGRESS` restores the stream; `--quiet` and
`RIPR_QUIET` always silence it), so following the printed `next=ripr explain`
line adds no progress lines to an agent's merged output. Human explain keeps
its progress (#13803).

### Python repair routes on every machine format (#17795)

Human output prints a Python preview finding's producer repair placement
(suggested test file, name, pytest node and verify command) and its first
`missing` line as `Missing check`, and JSON carries the same facts in
`repair_placement` and `missing[]`, whether or not the finding has a
`python_repair_card`. When human output prints the pytest route as a Bash
command, the command line contains only executable Bash; the verify confidence
prints on its own adjacent labelled line, so copying the command verbatim does
not copy display metadata (#17363). The agent, GitHub and SARIF formats
project them from one shared route
(`output::python_repair_card::python_repair_route`), defined for a
candidate-current, not base-side, Python preview `weakly_exposed` or
`reachable_unrevealed` finding with no `static_limit_kind`, not heuristic-only
(the Python no-action `heuristic_only` state), whose evidence names a
suggested test file, name, verify command and confidence. Everything else
gets no route on any format.

- Agent: `missing=` stays limited to a concrete producer discriminator
  (#13594); a card-less finding's `missing` line is guidance prose, never a
  value to assert. The route prints on its own
  `place=TEST|run=COMMAND|confidence=C` line, `TEST` the pytest node (or
  `FILE NAME`), `run=` the same root-bound pytest action human prints;
  `run_unverified=COMMAND` replaces it when only the producer's unconfirmed
  command is available, and neither prints when no command is available or
  the command holds a `|`. `check --format agent` prints it after each limited
  record's `stages=` row (and its `owner=` line, when printed); a card-less
  finding prints a record without `missing=` (#18397), so its route prints
  there as well as in the `next=ripr explain ... --format agent` drill-in.
  `explain --format agent` prints it after the `tK=` row of an `open=`
  record, followed by `advice=TEXT` (the producer's missing-check guidance)
  when no discriminator is named. Python findings never take the confirmed
  test-side gap branch (preview findings are never `gaps=` entries), so its
  `missing=` prose fallback does not apply to them. An explain finding that no earlier terminal
  rule opened takes the route's own `open=` terminal instead of the
  "no test-side gap is offered" `stop=`, and its `missing=` shows a
  discriminator only when the producer named one.
- GitHub: when the finding has neither a Python repair card nor a Python
  no-action note, the annotation appends `Python repair route: missing check:
  TEXT; strengthen `NAME` in `FILE`; verify `COMMAND`` (with `from `DIR/`` for
  a nested project) and the preview advisory qualifier.
- SARIF: under the same condition, `properties.python_repair_route` carries
  the suggested location, verify command (with `cwd`) and confidence, the
  guidance as `missing_check`, `repair_card_present = false` and
  `repair_packet_ready = false`. When no discriminator is named the message
  leads with `Missing check: TEXT` (bounded like a discriminator reason) and
  names `Suggested test: `TEST`; verify `COMMAND``.

The route is advisory placement only: it adds no repair card, agent packet,
receipt or gap count, and changes no class, severity or `verify=` record.

### Zero-gap limited records in `check --format agent` (#13594)

When `check --format agent` stops with no test-side gap and no open-limited
finding, it prints one record per limited finding, capped at five with the rest
counted, so an agent learns every limited finding exists rather than only a
`limits=` count. `missing=` stays limited to a concrete producer discriminator
on preview-limited evidence that is not also static-limited (#13594). Every
other limited record replaces `missing=` with `limit=KIND` (the producer's
static-limit kind in its serde spelling; the field is omitted when the
producer named none) and is followed by its `stages=` row and, when it
differs from the previous printed row's, an `owner=NAME` line, the function the
changed line belongs to (the explain grammar's `owner=`), so the row is
identified without the JSON document. `stop=` rows without `missing=` are
analyzer limits, not gaps. Records that carry a discriminator print
first, so the cap drops the least actionable rows. The dropped rows are named by
`FILE:LINE`, unconfirmed gaps (`unconfirmed_gaps=`) on one `+N more` line and
the other limited findings on another (#21275). The `next=ripr explain`
drill-in targets the first printed record. The terminal stays `stop=`; `limit=`
names what ripr could not establish, never a runtime outcome or a value to
assert.

An incomplete analysis prints the same records (#21275): one test title ripr
cannot index makes a run incomplete, and the changed lines are still where to
look. The terminal is then
`stop=analysis incomplete; retained findings are advisory, not a complete result`,
never `open=`, and no repair start is offered.

### Owner Lines On Every Agent Record

Every `check --format agent` record (gap, `open=` limited, and `stop=` limited
alike, with or without `missing=`) is followed after its `stages=` row by an
`owner=NAME` line when its owner differs from the directly preceding record's,
compared by the producer's full owner id so a same-named function in another
file still gets its own line (#19717). A row whose `missing=` already names the check needs no `ripr
explain`, so without this line an agent reading only the find output could not
tell which function its test must call. The line names the producer's probe
owner and nothing else; it adds no verdict.

## Test Mapping

- `crates/ripr/src/output/human/agent_tests.rs::agent_incomplete_run_lists_its_limited_rows` — #21275: an incomplete run lists its limited rows, bounded, under the incomplete terminal.
- `crates/ripr/src/output/human/triage/removal_action/tests.rs::removed_lines_name_their_static_evidence` — #15335 positive: removed lines name their class counts.
- `crates/ripr/src/output/human/triage/removal_action/tests.rs::a_moved_line_keeps_the_earlier_wording` — #15335 negative: a moved line keeps the generic base-side line.
- `crates/ripr/src/output/human/triage/removal_action/tests.rs::unresolved_or_empty_sets_keep_the_earlier_wording` — #15335 negative: unresolved currentness and empty sets.
- `crates/ripr/src/output/human/agent_tests.rs::agent_explain_navigation_preserves_scope_format_and_policy_compatibility` — three branches, source scopes, quoting and explicit-policy fallback.
- `crates/ripr/src/output/human/agent_suppression_policy_tests.rs::no_explicit_policy_leaves_bytes_unchanged` — default agent bytes omit `policy=`.
- `crates/ripr/src/output/human/agent_suppression_policy_tests.rs::empty_policy_match_still_discloses_policy_presence` — zero matches still print `policy=`.
- `crates/ripr/src/output/human/agent_suppression_policy_tests.rs::mixed_suppression_keeps_unsuppressed_gap_and_discloses_policy` — one suppressed, one gap retained.
- `crates/ripr/src/output/human/agent_suppression_policy_tests.rs::all_suppressed_is_a_policy_stop_not_done_or_clean` — explicit policy stop, not `done=`.
- `crates/ripr/src/output/human/agent_suppression_policy_tests.rs::policy_warnings_are_bounded_with_exact_omitted_count` — bounded `policy_warning=` plus `+K more`.
- `crates/ripr/src/output/human/agent_suppression_policy_tests.rs::incomplete_analysis_survives_explicit_policy` — `analysis=incomplete` independent of policy.
- `crates/ripr/src/cli/commands/check_argv_refusal_tests.rs::suppression_policy_is_not_refused_on_agent` — CLI admission for `agent`.
- `crates/ripr/tests/agent_compact_navigation.rs::agent_suppression_policy_cli::agent_cli_empty_policy_discloses_exact_counts_from_foreign_cwd` — foreign-cwd CLI count reconciliation (#13185).
- `crates/ripr/tests/agent_compact_navigation.rs::agent_suppression_policy_cli::agent_cli_all_suppressed_is_policy_stop_from_foreign_cwd` — all-suppressed policy stop (#13185).
- `crates/ripr/tests/agent_compact_navigation.rs::agent_suppression_policy_cli::agent_cli_malformed_policy_fails_closed_from_foreign_cwd` — malformed policy refusal (#13185).
- `crates/ripr/tests/agent_compact_navigation.rs::agent_suppression_policy_cli::agent_cli_live_explain_from_next_preserves_scope_and_policy` — live explain preserves scope and policy (#13185).
- `crates/ripr/tests/agent_compact_navigation.rs::compact_check_explain_context_journey_preserves_the_selected_subject` — literal built-binary check, explain and context journeys.
- `crates/ripr/src/output/human/agent_tests.rs::static_limited_run_stops_and_names_the_limit_instead_of_a_gap` — #13594: the limited finding is named by a row with neither `missing=` nor `limit=`; `limits=` and drill-in kept.
- `crates/ripr/src/output/human/agent_tests.rs::preview_limited_records_with_discriminators_cap_and_count_the_rest` — #13594 positive: discriminator records capped and counted.
- `crates/ripr/src/output/human/agent_tests.rs::mixed_limited_run_orders_discriminator_rows_first` — #13594: `next=` follows the printed record.
- `crates/ripr/tests/weak_reach_hint.rs::producer_evidence_and_public_renderers_agree_about_reach` — real shadow and direct-owner findings: digest hint agrees with JSON and full human reach (#7330).
- `crates/ripr/tests/weak_reach_hint.rs::unestablished_reach_never_takes_the_weak_discriminator_shortcut` — every non-`yes` reach state withholds the reaching-test hint (#7330).
- `crates/ripr/tests/weak_reach_hint.rs::guard_refusal_does_not_override_unestablished_reach` — guard refusal positive and unestablished-reach controls (#7330).
- `crates/ripr/tests/weak_reach_hint.rs::unrevealed_weak_reach_why_line_does_not_contradict_summary` — real proximity-only unrevealed finding names the file/name link; reach `yes` keeps the reaching-test hint (#15336).
- `crates/ripr/src/output/human/sections/classification_hint_tests.rs::unrevealed_weak_reach_names_the_link_only_for_proximity_summaries` — marker gate: non-marker weak, `No` and callee-only reach keep their hints (#15336).
- `crates/ripr/src/output/human/tests.rs::unconfirmed_reach_finding_renders_at_note_severity` — unsupported reach renders `note` on the digest, full and explain renders; reach `yes` keeps `warning`; configured `off` passes through (#15336).
- `crates/ripr/src/output/human/tests.rs::unconfirmed_reach_state_and_glossaries_do_not_claim_reach` — possible-gap `State:` words through first-run and repeat legend renders; legend and `human-full` `Terms:` never say these buckets prove reach; machine classes and counts are identical to the confirmed control (#15336).
- `crates/ripr/src/output/human/tests.rs::untied_strong_oracle_finding_renders_at_note_severity` — a marked weak finding renders `note`; the marker on another class is ignored; configured `off` passes through (#19531).
- `crates/ripr/src/output/human/triage.rs::start_here_ranks_untied_strong_oracle_behind_other_weak_gaps` — an unmarked weak gap leads a marked one; the marked one still leads a limited `no_static_path`, a static unknown and `exposed`; without the marker path order returns (#19531).
- `crates/ripr/src/output/json/findings_priority.rs::untied_strong_oracle_ranks_behind_other_weak_findings` — budget and `Hidden:` order (#19531).
- `crates/ripr/src/analysis/language/typescript/tests.rs::untied_strong_oracle_marker_only_on_the_two_untied_readings` — the producer marks the unrecognised-shape and unwitnessed-boundary readings only; a named boundary input, same-value literal inputs and `exposed` stay unmarked (#19531).
- `fixtures/typescript_vitest_ternary_boundary_off_input` and `fixtures/javascript_boundary_flip_returns_compared_operand` — negative controls: same-value literal inputs and a named comparable boundary keep `warning` and carry no marker; `fixtures/typescript_boundary_operand_arithmetic` and `fixtures/ts_field_update_getter_backed` — positive: `note` with the marker (#19531).

- `crates/ripr/src/output/human/agent_tests.rs::explain_agent_gap_is_one_record_one_test_open_terminal_and_context_next`
- `crates/ripr/src/output/human/agent_tests.rs::explain_agent_undiscriminated_gap_carries_owner_and_before_and_skips_context`
- `crates/ripr/src/output/human/agent_tests.rs::explain_agent_keeps_context_pointer_when_the_packet_holds_more`
- `crates/ripr/src/output/human/agent_tests.rs::explain_agent_lists_every_retained_related_test_in_place_of_the_context_pointer`
- `crates/ripr/src/output/human/agent_tests.rs::explain_agent_keeps_the_context_pointer_past_the_related_test_cap_or_display_limit`
- `crates/ripr/src/output/human/agent_tests.rs::explain_agent_prints_observed_inputs_only_when_it_drops_the_context_pointer`
- `crates/ripr/src/output/human/agent_tests.rs::explain_agent_before_line_is_omitted_when_it_repeats_the_expression`
- `crates/ripr/src/output/human/agent_tests.rs::explain_agent_exposed_finding_is_done_not_open`
- `crates/ripr/src/output/human/agent_tests.rs::explain_agent_limited_finding_stops_and_names_the_limit_without_a_gap_claim`
- `crates/ripr/src/output/human/agent_tests.rs::explain_agent_reach_limit_with_weak_row_is_open_without_a_missing_value`
- `crates/ripr/src/output/human/agent_tests.rs::explain_agent_agrees_with_check_agent_on_gap_membership`
- `crates/ripr/src/output/human/agent_tests.rs::explain_agent_record_cannot_be_forged_and_stays_static`
- `crates/ripr/src/output/human/agent_tests.rs::explain_agent_non_current_findings_fail_closed_with_a_currentness_stop`
- `crates/ripr/src/output/human/agent_tests.rs::explain_agent_suppressed_gap_is_not_open_but_unsuppressed_is`
- `crates/ripr/src/output/human/agent_tests.rs::check_agent_exposed_preview_finding_reads_done_not_stop` (#13803)
- `crates/ripr/tests/cli_progress.rs::explain_agent_format_on_a_pipe_is_silent_by_default` (#13803)
- `crates/ripr/tests/cli_smoke.rs::explain_format_agent_prints_compact_lines_and_json_is_refused`
- `crates/ripr/tests/cli_smoke.rs::explain_format_agent_from_artifact_replays_the_context_next_command`

- `crates/ripr/src/output/human/tests.rs::plain_language_default_and_glossed_human_full` (#10691: the default view carries none of probe, canonical gap, observable sink, unsuppressed, Missing discriminator; `human-full` keeps the glossed tokens)
- `crates/ripr/src/output/human/tests.rs::bounded_adapter_unavailable_limitation_is_one_plain_pointer` (#10691)
- `crates/ripr/src/output/human/tests.rs::render_finding_marks_a_match_arm_head_only_after_row`
- `crates/ripr/src/output/human/tests.rs::render_finding_adds_no_arm_note_when_the_after_row_is_complete`
- `crates/ripr/src/output/human/tests.rs::render_finding_arm_note_ignores_arrows_in_literals_and_comments`
- `crates/ripr/tests/cli_smoke.rs::check_human_full_marks_head_only_match_arm_after_row`
- `crates/ripr/src/output/human/tests.rs::render_finding_arm_note_preserves_literal_body_presence`
- `crates/ripr/tests/cli_smoke.rs::check_human_full_keeps_a_final_literal_arm_body_note_without_a_comma`
- `crates/ripr/src/analysis/classify/decision/tests.rs::infection_unknown_next_step_names_a_concrete_action`
- `crates/ripr/src/analysis/classify/decision/tests.rs::infection_unknown_next_step_only_names_condition_sides_for_predicates`
- `crates/ripr/src/output/human/tests.rs::human_evidence_spells_the_unconfirmed_observation_in_words`
- `crates/ripr/src/output/human/tests.rs::plain_observation_wording_handles_each_producer_form`
- `crates/ripr/src/output/human/tests.rs::shared_evidence_rows_spell_the_unconfirmed_observation_in_words`
- `crates/ripr/src/output/human/tests.rs::weakness_list_drops_producer_marker_but_keeps_embedded_token_and_json`
- `crates/ripr/src/lsp/tests.rs::finding_hover_spells_the_unconfirmed_observation_in_words`
- `crates/ripr/src/lsp/tests.rs::finding_hover_with_named_missing_discriminator_spells_markers_in_words`
- `crates/ripr/src/lsp/hover/seam_hover_tests.rs::seam_hover_spells_the_unconfirmed_observation_in_words`
- `crates/ripr/src/output/human/tests.rs::plain_wording_leaves_backticked_source_literals_alone`
- `crates/ripr/src/output/human/tests.rs::evidence_path_keeps_the_assertion_not_credited_reason_beside_flow_rows`
- `crates/ripr/src/output/human/tests.rs::plain_observation_wording_never_modifies_embedded_source_text`
- `crates/ripr/tests/observation_wording_python_literals.rs::single_backtick_before_the_token_prints_as_written`
- `crates/ripr/tests/observation_wording_python_literals.rs::bare_token_message_prints_as_written`
- `crates/ripr/tests/observation_wording_source_literals.rs::renamed_parameter_equal_to_the_token_prints_as_written`
- `crates/ripr/tests/observation_wording_source_literals.rs::renamed_parameter_containing_the_token_prints_as_written`
- `crates/ripr/tests/observation_wording_source_literals.rs::ordinary_parameter_keeps_the_prose_free_of_the_raw_marker`
- `crates/ripr/src/output/human/tests.rs::no_static_path_weakness_list_drops_restated_evidence` (a `no_static_path` finding's Weakness list and digest pointer omit the three generic entries its Evidence block already states as `no`; distinct entries and other classes are unchanged)
- `crates/ripr/tests/agent_stub_at_disclosure.rs::non_rust_paths_refuse_before_rust_analysis_and_never_write`
- `crates/ripr/tests/agent_stub_at_disclosure.rs::python_marker_without_config_keeps_feature_admission`
- `crates/ripr/tests/agent_stub_at_disclosure.rs::malformed_config_precedes_non_rust_stub_refusal`
- `crates/ripr/tests/agent_stub_at_disclosure.rs::rust_paths_keep_ready_missing_and_malformed_results`
- `crates/ripr/tests/agent_stub_compiles.rs::kind_not_found_refusal_preserves_the_requested_probe_family`
- `crates/ripr/tests/agent_stub_compiles.rs::kind_nearest_hint_filters_before_the_cap_and_recovers_the_error_stub`
- `crates/ripr/tests/agent_stub_compiles.rs::kind_not_found_without_a_matching_family_suggests_no_other_seams`
- `crates/ripr/tests/agent_stub_compiles.rs::kind_suffix_refusal_does_not_claim_filtered_family_is_absent`
- `crates/ripr/src/output/human/tests.rs::bounded_human_output_caps_many_findings_and_reports_omitted_count`
- `crates/ripr/src/output/human/tests.rs::terminal_safe_escapes_controls_and_bidi_but_keeps_lines_and_tabs`
- `crates/ripr/tests/hostile_repos.rs::terminal_control_bytes_in_repo_text_never_reach_the_terminal`
- `crates/ripr/tests/hostile_repos.rs::control_bytes_in_names_and_config_never_reach_github_output_stderr_or_commands`
- `crates/ripr/src/output/human/tests.rs::bounded_human_output_does_not_select_exposed_over_non_exposed_repair`
- `crates/ripr/src/output/human/tests.rs::bounded_human_output_reports_missing_scope_as_start_here_state`
- `crates/ripr/src/output/human/tests.rs::start_here_prefers_a_python_finding_with_a_repair_card`
- `crates/ripr/src/output/human/tests.rs::bounded_human_output_keeps_preview_language_in_preview_limited_state`
- `crates/ripr/src/output/human/tests.rs::bounded_human_output_prefers_stable_gap_over_preview_with_route`
- `crates/ripr/src/output/human/tests.rs::bounded_human_output_reports_no_actionable_gap_when_all_findings_suppressed`
- `crates/ripr/src/output/human/tests.rs::digest_labels_observation_rationale_as_observed_advisory_for_exposed`
- `crates/ripr/src/output/human/tests.rs::digest_keeps_missing_discriminator_label_for_non_exposed_classes`
- `crates/ripr/src/output/human/tests.rs::preview_limited_safe_action_names_terminal_manual_step_for_closed_packet`
- `crates/ripr/src/output/human/tests.rs::preview_limited_safe_action_says_no_repair_for_exposed_typescript`
- `crates/ripr/src/output/human.rs::tests::preview_limited_closed_packet_unknown_class_asks_for_manual_check`
- `crates/ripr/src/output/human/tests.rs::preview_limited_closed_packet_shows_validator_cause_over_preamble`
- `crates/ripr/src/output/human/tests.rs::preview_limited_safe_action_names_complete_but_advisory_packet`
- `crates/ripr/src/output/human/tests.rs::preview_limited_safe_action_names_limitation_block_when_no_fields_missing`
- `crates/ripr/src/output/human/tests.rs::preview_limited_safe_action_uses_closed_packet_line_without_static_limit_kind`
- `crates/ripr/src/output/human/tests.rs::preview_limited_python_no_static_path_names_untested_code`
- `crates/ripr/tests/cli_smoke.rs::check_python_finding_without_repair_card_names_the_terminal_manual_step`
- `crates/ripr/tests/cli_smoke.rs::check_python_finding_with_repair_card_points_at_the_card`
- `crates/ripr/src/output/human/tests.rs::human_full_preserves_legacy_all_findings_output`
- `crates/ripr/src/output/format/tests.rs::parses_human_full_aliases`
- `crates/ripr/src/output/format/tests.rs::human_full_is_not_repo_scope`
- `crates/ripr/src/cli/commands.rs::tests::repo_scope_format_with_base_emits_scope_warning`
- `crates/ripr/src/cli/commands.rs::tests::repo_scope_format_with_diff_emits_scope_warning`
- `crates/ripr/src/cli/commands.rs::tests::diff_json_with_base_does_not_emit_repo_scope_warning`
- `crates/ripr/src/output/first_pr/tests.rs::first_pr_check_missing_packet_error_explains_validate_only_mode`
- `crates/ripr/src/output/first_pr/tests.rs::first_pr_write_command_preserves_explicit_gap_ledger_only`
- `crates/ripr/src/output/first_pr/tests.rs::first_pr_write_command_renders_only_an_explicit_base`
- `crates/ripr/tests/cli_smoke.rs::first_pr_check_missing_packet_suggests_rooted_out_dir`
- `crates/ripr/tests/cli_smoke.rs::first_pr_check_missing_packet_recovers_without_a_resolvable_base`
- `crates/ripr/tests/cli_smoke.rs::first_pr_check_recovery_write_resolves_the_default_base`
- `crates/ripr/src/output/human/tests.rs::evidence_window_discloses_related_tests_cap`
- `crates/ripr/src/output/human/tests.rs::evidence_window_discloses_observed_values_cap`
- `crates/ripr/src/output/human/tests.rs::evidence_window_observed_values_pointer_names_json_cap_beyond_it`
- `crates/ripr/src/output/human/tests.rs::digest_related_test_line_carries_the_total`
- `crates/ripr/src/output/human/tests.rs::digest_missing_discriminator_discloses_one_of_n_window`
- `crates/ripr/tests/cli_smoke/discarded_matches.rs::bounded_legend_capture_projection_is_exact_and_preserves_evidence`
- `crates/ripr/src/output/human/tests.rs::hidden_block_lists_omitted_findings_by_file_line_and_class`
- `crates/ripr/src/output/human/tests.rs::hidden_block_all_base_side_run_names_base_side_evidence`
- `crates/ripr/src/output/human/tests.rs::hidden_block_unresolved_subject_run_names_the_unknown_not_base_side`
- `crates/ripr/src/output/human/tests.rs::hidden_block_mixed_currentness_run_names_base_side_and_unresolved_counts`
- `crates/ripr/src/output/human/tests.rs::hidden_block_list_discloses_remainder_beyond_its_window`
- `crates/ripr/src/output/human/tests.rs::hidden_block_window_names_gap_findings_before_already_noticed_ones`
- `crates/ripr/src/output/human/tests.rs::hidden_block_remainder_names_each_unlisted_class_by_position`
- `crates/ripr/src/output/human/tests.rs::hidden_block_groups_same_owner_class_and_reason_into_one_row`
- `crates/ripr/src/output/human/tests.rs::hidden_block_window_counts_grouped_rows_and_remainder_findings`
- `crates/ripr/src/output/human/tests.rs::hidden_block_names_gaps_in_one_file_on_one_row`
- `crates/ripr/src/output/human/tests.rs::hidden_block_keeps_owner_less_rows_apart_and_orders_mixed_rows`
- `crates/ripr/src/output/human/tests.rs::hidden_block_window_ranks_a_group_by_its_best_member`
- `crates/ripr/src/output/human/triage/possible_gaps/tests.rs::possible_gaps_share_a_row_per_file_and_class_and_the_rest_is_counted`
- `crates/ripr/src/output/human/triage/possible_gaps/tests.rs::gaps_past_the_fifth_row_are_counted`
- `crates/ripr/src/output/human/triage/possible_gaps/tests.rs::old_code_alone_and_a_row_with_a_command_id_keep_their_rows`
- `crates/ripr/src/output/human/triage/possible_gaps/tests.rs::a_row_with_many_separate_lines_gives_the_span_and_the_count`
- `crates/ripr/src/output/human/triage/possible_gaps/tests.rs::unique_line_hidden_row_stays_file_line_only`
- `crates/ripr/src/output/human/triage/possible_gaps/tests.rs::shared_line_hidden_row_prints_finding_id`
- `crates/ripr/src/output/human/triage/possible_gaps/tests.rs::multiple_hidden_rows_on_the_same_line_each_print_an_id`
- `crates/ripr/src/output/human/triage/possible_gaps/tests.rs::hidden_row_sharing_a_line_with_a_visible_finding_prints_id`
- `crates/ripr/tests/hidden_explain_shared_line.rs::hidden_row_id_reaches_explain_in_one_step`
- `crates/ripr/src/output/human/triage/possible_gaps/tests.rs::five_row_cap_applies_after_ambiguous_rows_split`
- `crates/ripr/src/output/human/triage/tests.rs::check_adapter_alternates_follow_the_shared_priority_not_report_order`
- `crates/ripr/src/output/human/triage/tests.rs::start_here_does_not_rank_an_unprintable_route_as_a_repair_route`
- `crates/ripr/src/output/human/triage/tests.rs::start_here_leads_with_an_unexplained_no_path_line` (#21212)
- `crates/ripr/src/output/human/triage/tests.rs::an_unexplained_no_path_lead_keeps_the_run_state_and_yields_to_unread_tests` (#21212)
- `crates/ripr/tests/check_repair_agree.rs::a_no_path_lead_keeps_the_repair_start_of_the_gap_behind_it` (#21212)
- `crates/ripr/src/output/json/findings_priority/tests.rs::preview_and_base_side_no_path_findings_do_not_lead` (#21212)
- `crates/ripr/src/output/human/triage/tests.rs::start_here_orders_static_limited_findings_by_evidence_not_class`
- `crates/ripr/src/output/human/tests.rs::hidden_identity_completeness_requires_unbounded_json`
- `crates/ripr/src/output/human/tests.rs::hidden_identity_window_discloses_only_a_real_tail`
- `crates/ripr/src/output/json/tests.rs::check_findings_completeness_at_byte_boundary`
- `crates/ripr/src/output/human/tests.rs::long_gap_id_is_capped_in_the_default_view_and_short_ids_are_whole`
- `crates/ripr/src/output/github/tests.rs::render_caps_a_huge_canonical_gap_id_in_the_annotation`
- `cargo xtask goldens check`

## Implementation Mapping

| Component | Location |
|---|---|
| Format enum and aliases | `crates/ripr/src/output/format.rs` |
| Bounded/default human renderer | `crates/ripr/src/output/human.rs` |
| Triage selection and state text | `crates/ripr/src/output/human/triage.rs` |
| Finding digest renderer | `crates/ripr/src/output/human/sections.rs` |
| Format dispatch | `crates/ripr/src/output/render.rs` |
| Repo-scope warning and suppression-policy wording | `crates/ripr/src/cli/commands.rs` |
| Kind-scoped agent-stub not-found guidance | `crates/ripr/src/app/test_stub.rs` |
| CLI help | `crates/ripr/src/cli/help/core.rs` |
| First-pr missing-packet recovery | `crates/ripr/src/output/first_pr.rs` |
| First-pr command parser and options | `crates/ripr/src/cli/commands/first_pr.rs` (parser); `crates/ripr/src/output/first_pr/options.rs` (`FirstPrOptions` and helpers) |
| Full-human fixture projection guard | `xtask/src/main.rs` |
| Output contract docs | `docs/OUTPUT_SCHEMA.md` |
| Human golden fixtures | `fixtures/*/expected/human.txt` |
| Full-human projection fixtures | selected `fixtures/*/expected/human-full.txt` |

## CI Proof

- `cargo test -p ripr output::human --lib`
- `cargo test -p ripr output::format --lib`
- `cargo test -p ripr repo_scope_format --lib`
- `cargo test -p ripr diff_json_with_base_does_not_emit_repo_scope_warning --lib`
- `cargo test -p ripr first_pr_check_missing_packet_error_explains_validate_only_mode --lib`
- `cargo test -p ripr first_pr_write_command_preserves_explicit_gap_ledger_only --lib`
- `cargo xtask goldens check`
- `cargo xtask check-output-contracts`
- `cargo xtask check-static-language`
- `cargo xtask check-traceability`
- `cargo xtask check-spec-format`
- `cargo xtask check-spec-numbering`
- `cargo xtask check-doc-index`
- `cargo xtask check-pr`

## Metrics

- Default human output line count is bounded by rendering one selected finding
  digest plus hidden-count pointers instead of every finding body.
- The hidden-count line is rendered only when it reports a non-zero omission,
  so a bounded run that omitted nothing costs two trailing lines, not four.
- `human-full` remains available for full evidence inspection.
- Repo-scoped formats disclose when diff-bounding flags do not bound the run.

## Acceptance Examples

1. A run with hundreds of findings emits one `Start here:` block, omits the
   lower-priority finding bodies, and points to `--format human-full` and
   `--format json`.
2. A non-exposed repair candidate beats an `exposed` finding that only carries
   generic next-step text.
3. A preview-language finding with a repair route renders
   `State: preview_limited`, not `top_gap`.
4. A stable Rust repair candidate outranks a preview-language finding that
   only carries advisory repair text.
5. When all findings are suppressed by policy, the output renders
   `State: no_actionable_gap` with suppression-specific recovery text rather
   than naming a missing static limitation.
6. Bare no-scope empty output renders `State: missing_scope` and keeps the
   no-scope disclosure.
7. `--format human-full` renders every visible finding body.
8. `--format repo-exposure-json --base origin/main` emits the repo-scope
   warning.
9. A run whose findings all fit in the bounded view renders the `More:` line
   that names the two other formats, and no `Hidden:` heading and no
   `0 lower-priority finding(s) omitted` line.
10. A run that omitted at least one finding renders `Hidden:` with the non-zero
    count line above the same `More:` line. When the omitted set includes
    preview-language or non-Rust identity, that line names the per-language
    counts; a Rust-only remainder stays the count line alone.
11. `ripr explain <exposed finding> --format agent` prints `done=`; the same
    finding marked base-deleted prints a `stop=` naming `base_deleted`, and a
    policy-suppressed weak gap prints a suppression `stop=` rather than `open=`.
