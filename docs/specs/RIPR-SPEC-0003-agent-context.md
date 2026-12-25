# RIPR-SPEC-0003: Agent Context Packet

Status: accepted

## Problem

A diagnostic is not enough for a coding agent. The agent needs a compact,
grounded test-writing brief that states what behavior changed, what evidence was
found, what discriminator is missing, and what test shape should be added.

## Behavior

`ripr context --json` should emit a packet optimized for writing one targeted
test.

Finding selection is a prerequisite for both `context` and its `explain`
sibling. Both accept `--at <finding-id|file:line>`. `explain` also accepts the
selector positionally, and `context` accepts `--finding` as an alias. Pass
one selector per invocation. A missing location-shaped selector such as `src/lib.rs:abc` or
`:::` should explain `file:line` syntax and a positive decimal line number.
Syntax guidance follows unsuccessful selection; it must preserve exact-ID
matching and location matching. A well-formed missing ID or
location remains a lookup miss. Fresh-analysis recovery must list findings
with the requested root and explicit diff scope so a corrected selector can
be retried from another working directory. After an implicit dirty-worktree
analysis misses, the first listing intentionally selects committed history,
with the analyzed worktree listing second (RIPR-SPEC-0116). This recovery-only
exception does not change analysis or explicit worktree/diff/artifact choices.
Committed-history recovery explicitly selects
`--committed` on check, explain and context, including when tracked worktree
edits would change the default. A committed check's printed drill-ins and
context's reciprocal explain command retain that choice. Without an explicit
source, the CLI siblings follow check's dirty-worktree default. Explicit
`--worktree`, supplied `--diff`, and verified `--from` replay retain their own
input sources. `--committed` conflicts with those three explicit sources and
refuses before input or root reads. Misses remain exit 2 with no machine stdout.
A selector naming several findings (for example two findings at one
`file:line`, or a canonical gap identity shared by grouped findings) refuses
as ambiguous with the bounded candidate finding IDs instead of silently
selecting the first match; ambiguity is the same usage-class refusal as a
miss. A unique canonical gap identity (`gap:...`) resolves exactly its
finding, like a unique finding ID — including the hash form `gap:<16hex>`
that JSON outputs emit for the canonical gap: both spellings of one gap
resolve through the same seam-to-finding binding, on fresh and `--from`
replay paths alike. A seam-shaped selector whose reverse lookup hits a
budget-truncated seam inventory refuses as undecidable instead of rendering
a clean miss the lookup did not establish: the refusal names the
truncation, the wider-budget recovery, and the listing route.

On a fresh `context` or `explain` lookup miss, retain the check producer's
detected-but-unanalyzed language advisories and non-success language-run
reasons under `Analysis limitations for this run:`. Reuse the producer's
configured-off versus unavailable-binary recovery and TypeScript/JavaScript
family names. This describes the run's scope; capped sample paths do not
establish that a limitation caused this particular selector to miss. Preserve
the selector's syntax/seam guidance and effective root/base/source/mode retry.
Successful selection, ambiguity and ordinary misses without such limitations
retain their existing behavior. Recorded `--from` lookups do not infer these
facts from ambient configuration: the artifact has no complete advisory carrier.
Exit 2, prose stderr and empty stdout remain the miss contract (#10720).

A well-formed `file:line` miss on any route (fresh or `--from`) adds one
bounded sentence naming where this scope's findings are (#14384): up to five
lines with findings in the named file (then "and N more"), shown
root-relative, counting other files the path also matches, with a suggested
`file:line` that the same resolver selects as exactly one finding (or a
pointer to probe ids when every listed line holds several); otherwise up to
five files that hold findings; otherwise that the scope has none. A
`file:line:column` selector, including one on an extensionless file, is told
to drop the column; the miss cause and this sentence share one column-form
detector (#14511). Id selectors keep
their existing miss text, and the typed selector never enters a command. On a
fresh run whose miss-cause clause (#14077) already names the same file's
other finding lines, that sentence is not repeated. That clause offers for
retry only lines the same resolver selects as exactly one finding, and names
lines several findings share with a pointer to probe ids (#14492).
The empty-scope and other-file forms claim no findings exist only when the
run is known complete: a fresh run with an incomplete producer outcome, a
partial diff scope, a non-`Ok` language run or unanalyzed preview files says
analysis was incomplete (#14406), stated once when the miss cause already
says so, and a replayed `--from` miss says the artifact does not
record whether its run was complete (#14440), so a finding there may be
missing. When no finding path matches exactly but one matches ignoring ASCII
case, the sentence starts "Paths match case-sensitively." and names the
correctly cased file and selector; resolution itself stays case-sensitive
(#14416). For such a path-shaped selector the fresh-run miss cause gives
no clause of its own, so it never calls a wrong-case path present but
finding-free on a case-insensitive filesystem while this sentence names its
findings (#14676).

A fresh committed-history miss (not a working-tree run) whose base names
HEAD's own commit on the checked-out branch, with `HEAD~1` resolvable, adds
one clause after the same-scope listing: that range is empty and the listing
names no ids, and the last commit's ids are listed by the rooted
`ripr check --root <root> --committed --base HEAD~1 --format json` (`--committed`
keeps the retry on committed history when the working tree is dirty; an
explicit `--base` alone would read the working tree). The decision and the
command come from the same owner as `ripr check`'s empty-range scope route
(#14423), so a default or explicit base spelled as the checked-out branch's
short name (or the `origin/<branch>` form that owner admits) gets the clause,
while another spelling of the same commit such as `refs/heads/<branch>`, a
nonempty range, a root commit, or a range emptied by untracked or ignored
source files does not (#16522).

The packet should include:

- task kind
- finding identity
- changed expression or behavior
- owner symbol
- recommended test location
- related existing tests
- the matched related-test row count before the packet's display window
- fixture or builder hints
- missing input values
- missing oracle shape
- suggested assertion shapes
- confidence
- stop reasons

## Required Evidence

### Bounded related-test totals (#8952)

The shared packet DTO and JSON renderer retain `Finding::related_tests_total()`
as `related_tests_total` beside the bounded `related_tests` window. Identical
eight-row windows with matched totals of 12 and 13 remain distinguishable.
The count uses the existing retained-count fallback and floor for legacy or
underspecified metadata, before applying the packet's display limit. A zero
display limit preserves the total. Rendering preserves producer evidence,
witnesses, selection and identity algorithms.

### Missing-discriminator parity with check (#10516)

The packet's top-level `missing_discriminators` entries equal the
`ripr check --json` finding's entries field for field: `value`, `reason` and
`flow_sink` (`{kind, text, line}` or `null`), rendered through check's own
flow-sink writer. The field is additive within packet version `1.1`.
`witness.missing_discriminators` keeps the full fact, including the sink
`owner` and the discriminator `shape`.

### Unknown finding guidance (#7477)

For `infection_unknown`, `propagation_unknown`, and `static_unknown`, explain
renders the same reconciled next step as JSON findings and context, once, in its
`Next step` section; the verdict block points there instead of repeating it. A
finding with no recommended step keeps the step under `To investigate this
uncertainty:` in the verdict block. This is an evidence-resolution experiment, not a
promise that a test changes the static verdict or proof that a test is missing.
Existing producer-specific limitation advice remains authoritative.

Rust guidance follows the actual stop reasons: trace computed inputs (including
default/empty cases), inspect macro output/effects, or inspect a changed
declaration and the behavior consuming it. Inspect what the related test
actually checks without presupposing that an assertion exists. Inspect any
existing assertion before adding or strengthening a test, and do so only when
that inspection establishes a gap. Compare the original and changed
implementations with the project's configured test runner (`cargo test` for
ordinary Cargo tests); custom harnesses can require their own selector arguments.
The static classification may remain unknown. Neither macro expansion nor
fixture/builder value mapping is unlocked by choosing a wider analysis mode or
an undocumented `ripr.toml` key.

Decidable findings retain their concrete `To change the verdict` recipes,
except where the finding's own Next step rules a test of the owner out: base-side
evidence (`base_deleted`, `moved_or_renamed`) is not an edit target (#15271), a
Cargo build script cannot be called by a package test, and a test of an
assertion-shaped helper would test the oracle (#15538). A finding whose reach
stops at a named unresolved edge likewise prints that edge's guidance
instead. Those findings print their Next step and no recipe.
Unknown explain glosses must preserve the domain's meaning: a changed Rust
declaration can lack an analyzed function owner, a macro need not be procedural,
and fixture/async mentions are heuristic limits rather than execution facts.

The context packet should be grounded in a selected finding and include enough
evidence for a human or agent to write one targeted test without broad repo
guesswork.

## Acceptance Examples

```json
{
  "task": "write_targeted_test",
  "finding": {
    "kind": "boundary_gap",
    "changed_expression": "amount >= discount_threshold"
  },
  "recommended_test_location": "tests/pricing.rs",
  "related_existing_tests": ["premium_customer_gets_discount"],
  "missing_input_values": ["discount_threshold"],
  "missing_oracle_shape": ["exact assertion on Quote.total"],
  "suggested_assertions": ["assert_eq!(quote.total, expected_total)"],
  "confidence": "medium",
  "stop_reasons": []
}
```

## Non-Goals

The context packet should not:

- generate complete tests by itself
- claim real mutation outcomes
- include broad unrelated repository context
- omit stop reasons when static evidence is incomplete

## Test Mapping

Tests:

- golden context packet for boundary gap
- golden context packet for weak error oracle
- golden context packet for unknown propagation
- LSP copy-context packet equality with CLI context packet
- malformed-location guidance and valid-ID/location retry through both CLI siblings
- unknown explain guidance on three real Rust fixtures across draft/fast/deep/ready,
  with literal finding/class/reason identity, human/JSON section parity, and
  scope-preserving context replay
- retained boundary, missing-assertion, and no-path verdict-change recipes
- `crates/ripr/tests/context_json_schema.rs` — every packet of eight committed
  fixtures and a git fixture conforms to `schemas/ripr/context.schema.json`,
  and its top-level `missing_discriminators` equal its check finding's array
- `crates/ripr/tests/cli_smoke/selector_language_recovery.rs` — fresh disabled,
  unavailable-binary and enabled-run scope, exact retry replay from a separate
  Git repository, capped samples, mixed-language hits, and artifact non-invention;
  the enabled-Perl no-packet row requires a `lang-perl` test build

## Implementation Mapping

Modules:

- `domain` context data types
- `app` context use case
- `output::json`
- `lsp` code action bridge

## Metrics

- context packets with related tests
- context packets with missing input values
- context packets with suggested assertion shapes
- context packets with stop reasons when unknown
