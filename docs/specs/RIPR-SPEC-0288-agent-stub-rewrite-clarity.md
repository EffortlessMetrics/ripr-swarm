# RIPR-SPEC-0288: Agent stub rewrite clarity contract

Status: proposed

Owner: product / cli

Created: 2026-10-20

Linked proposal:

- None yet

Linked ADRs:

- None yet

Linked plan:

- None yet

Linked issues:

- #8891 (split from #8766: a second `ripr agent stub --write` for the same
  seam must report the existing stub and must not misdescribe it)

Linked PRs:

- None yet

Support-tier impact:

- None under [SUPPORT_TIERS.md](../status/SUPPORT_TIERS.md). The `rust_test_stub` document (schema `0.2`) gains one additive
  `already_present` boolean; no command accepts or executes anything new.

Policy impact:

- No new exposure class, oracle kind, severity, or stage-state value. The
  new JSON field is additive on schema `0.2`; `written` keeps its meaning
  (this run appended the stub).
- Behavior ownership stays with the stub surfaces: stub production and
  placement remain RIPR-SPEC-0003-family / #5471 territory, and the
  agent-brief omission vocabulary remains the brief's own contract. This
  spec records the stub-path rewrite-truth contract those surfaces must
  honor.

## Problem

`ripr agent stub --write` run twice for the same seam taught the wrong
lesson twice:

1. The second run wrote a duplicate test with a `_2` suffix. The stub
   producer's name-collision loop (`unique_test_name`) exists so a
   genuinely different test that happens to share the generated name is
   not shadowed; but a second run for the same seam recomputes
   byte-identical text, so the collision is ripr's own earlier write and
   the honest answer is "the stub is already there", not a second file
   edit.
2. After the first write, the stub's own seam classifies
   `strongly_gripped` (it is exposed: the test ripr wrote already grips
   it). The disclosure reused the agent packet/brief omission wording
   verbatim — "is configured off for strongly_gripped seams and is not
   included in agent results". That is false on the stub path: nothing
   was configured off. The default `Off` seam severity for
   `strongly_gripped` is the agent-brief rendering policy (exposed seams
   are not brief repair targets), not a user configuration, and the seam
   is omitted because its tests already discriminate it — the opposite of
   disabled.

## Behavior

### Already-written detection (#8891 item 1)

When the stub's uniqueness scope (the placement file's current text) already
contains the test function ripr would write — same attributes, signature and
body, compared modulo line endings, per-line indentation, blank lines and pure
comment lines — the stub is flagged `already_present`:

- `RustTestStub.already_present` is `true`; `test_name` is the name of the
  identical function on disk (the base name, or the `_2`, `_3`, … suffix an
  earlier write used after a collision), and `text` is the function ripr
  would render. The no-edit guarantee is the CLI skip, not an empty `text`.
- A repeated `--write` does not touch the file. Human output says
  `Stub already written at <file>:<line> ...` and still prints the run
  command; the JSON document stays `state: "ready"`, sets
  `"already_present": true`, and keeps `"written": false` (nothing was
  appended this run).
- A name collision with genuinely different content (a user's own test that
   shares the generated name) is unchanged: the name still suffixes
  (`_2`, …) and the write proceeds. Only an identical recompute under a
  candidate name is treated as already written, so a repeated write after a
  collision reports the existing `_2` stub instead of writing `_3`.
- The detection is content comparison, not bookkeeping: it does not matter
  which command or run inserted the text.

### Truthful strongly_gripped disclosure (#8891 item 2)

On the stub path, the grip-class disclosure names the real reason:

- `strongly_gripped` warns `seam <id> is strongly_gripped: existing tests
  already discriminate it, so this stub is an optional scaffold for the location you named, not evidence of a missing discriminator`. The word
  "configured off" must not appear: the default `Off` severity for the
  class is policy, and the classification counterpart (`exposed`) is the
  state, not a suppression.
- A class a user severity actually disables keeps the packet/brief wording
  (`seam <id> is configured off for <class> seams and is not included in
  agent results`): there the config is the real reason.
- The stub's own seam is not `strongly_gripped` while its expected value is
  still an unfilled placeholder (`let expected: i32 = todo!(..)`), because
  that assertion pins no value (#14810); for the stub fixture it classifies
  `propagation_unknown`. In that state the second `--write` emits no
  grip-omission warning at all: the class is headline-eligible, so nothing
  is omitted. The contract is that it must not claim `strongly_gripped` and
  must not say "configured off". Once the value is filled in, the seam is
  `strongly_gripped` again and the warning above applies.
- The disclosure remains a warning, not a refusal: a `strongly_gripped`
  seam stays `state: "ready"` / exit 0 (RIPR-SPEC-0003-family scaffold
  semantics, #7290).

### Return-value stubs assert on the owner call inline (#13602)

A return-value stub whose return type is `PartialEq + Debug` and that has no
error-variant shape asserts on the owner call directly:
`assert_eq!(find_sku(skus, name), expected);`. It does not bind the call to
`let actual` first. The `reveal` stage confirms observation of a returned value
by matching the owner call's argument tokens in the assertion operand; a
let-bound `actual` carries none, so the filled stub's own assertion read as
`miss=observation_unconfirmed` and the stub never closed the gap it was written
for. Error-variant (`matches!`) and non-`PartialEq` shapes keep the
`let actual` binding, because their assertion is not an equality on the call.
An owner that can mutate its inputs (`&mut self` or a `&mut` argument) also
keeps the binding, made once before `expected`, so an expected value derived
from post-call state still reads that state after the call.
This changes the emitted stub only; classifier credit rules are unchanged.

### Repair start names the focused run command (#14320)

The human `ripr repair` / `ripr agent repair --phase before` start prints `Run
the new test: <command>` before the continue line when the recommended test's
exact command is established, spelled like the stub run command: a file in an
integration target runs as `--test TARGET NAME` when the package's manifest or
`tests/` discovery names that target (`harness = false`, `required-features`
and an unestablished `autotests` leave it unnamed) and the name is a plain
cargo target name (ASCII alphanumerics, `_`, `-`, not starting with `-`). The
manifest path renders natively, so a literal `\` in a Unix checkout root is
kept. Every other case gets no line, the packet's name filter staying the only
hint: inline module tests (whether a by-name run reaches one depends on `[lib]
test`, `cfg` and feature gates and `#[path]` resolution that a static walk
cannot settle, and a wrong filter runs 0 tests and exits 0), `src/tests/`
module files, benches, examples and build scripts, a registered target ripr
cannot name, a non-Rust file, a non-identifier test name, or a file outside
any package. JSON output is unchanged.

`ripr continue` prints the same command again under its `Next:` line when the
attempt improved and the caller reported no test run (#21836). It is worked out
from the attempt's packet by the same rule, so a start that printed no command
is followed by a finish that prints none. The packet's bare `cargo test NAME`
is not printed: from the repository root it reaches no test of a member crate
and exits 0.

### Fill-in guidance names the discriminating input (#15281)

A fill-in label for a predicate seam names the inputs where the changed
predicate and its likely neighbor disagree. It does not restate the predicate.
Inputs that merely satisfy the changed predicate pass under both spellings.

- A seam whose whole expression is one `&&` or `||`, optionally inside outer
  parentheses, names the split, for
  example `exactly one of `in_stock` and `paid` is true (where `||` and `&&`
  differ)`.
- A longer chain (`a || b || c`, `a || b && c`) does not say which part
  changed (#22540). The label asks for inputs where only the changed part
  decides: `only the changed part of the `||` condition decides: every other
  part is false (a true one hides the change)`, and `true`/`false` the other
  way round for an outermost `&&`. A chain with a `let` part keeps the plain
  description. `--write` recognizes a stub an earlier ripr wrote with the whole
  chain in this place.
- An input that only a condition beside the changed one reads must keep that
  condition from deciding (#22540). For `a || b || c` with `a || b` changed the
  label is `choose `c` so that `c` is false (otherwise it hides the change)`;
  beside `&&` it asks for a true one. A `let` condition asks for nothing.
  `--write` recognizes a stub an earlier ripr wrote without this ask.
- Quoted code leaves its comments out, so a `//` comment from a condition
  written over several lines does not read as code (#22540).
- A relational boundary that reads receiver state (`self.len > MAX`) names that
  state on the receiver binding with the same receiver note a match-arm stub
  uses: `; for this case, set it so `subject.len == MAX``. The note goes on the
  constructed receiver's comment or on the fill-in receiver's label. A boundary
  that reads a parameter (`self.tokens > n`) adds no receiver note, because that
  parameter's own fill-in already reaches the boundary. A field that shares a
  parameter's name (`self.len` with a `len` parameter) is not a parameter read,
  and only receiver paths (`self.`) are respelled, so `self::MAX` stays as
  written.

These change the emitted stub text only. Classifier credit rules are unchanged.

## Required Evidence

- A second `--write` for the same seam leaves the file with exactly one
  test function for the seam, reports "already written" with the run command
  on the human surface, and emits `state: "ready"`,
  `already_present: true`, `written: false` under `--json`.
- A same-named test with different content still receives the `_2` suffix
  and a normal write.
- The `strongly_gripped` disclosure on the stub path names the grip and the
  real reason, never "configured off"; a config-disabled class (for
  example `weakly_gripped = "off"` in `ripr.toml`) still reads "configured
  off". While the stub's expected value is an unfilled placeholder the seam
  is not `strongly_gripped` (#14810; `propagation_unknown` for the stub
  fixture), so the second write emits no grip-omission warning and must not
  claim `strongly_gripped`.

## Test Mapping

- `crates/ripr/src/analysis/test_stub/tests.rs::recomputed_stub_for_the_same_seam_is_flagged_already_present`
- `crates/ripr/src/analysis/test_stub/tests.rs::same_named_but_different_test_still_suffixes`
- `crates/ripr/src/cli/commands/agent_stub_tests.rs::second_write_for_the_same_seam_reports_already_written`
- `crates/ripr/src/cli/commands/agent_stub_tests.rs::strongly_gripped_stub_names_the_real_reason`
- `crates/ripr/src/cli/commands/agent_stub_tests.rs::config_disabled_class_stub_keeps_the_configured_off_wording`
- `crates/ripr/tests/agent_stub_at_disclosure.rs::second_write_reports_already_written_instead_of_a_duplicate`
- `crates/ripr/tests/agent_stub_compiles.rs::at_kind_stub_discloses_strongly_gripped_classification`
- `crates/ripr/src/app/test_stub/tests.rs::focused_test_run_command_names_the_target_or_refuses`
- `crates/ripr/src/app/test_stub/tests.rs::focused_test_run_command_keeps_a_literal_backslash_unix_root`
- `crates/ripr/src/cli/commands/agent_before_phase_stdout_tests.rs::human_stdout_names_the_focused_test_command_when_known`
- `crates/ripr/tests/cli_smoke/agent_output_budget.rs::agent_repair_start_prints_one_next_command_inside_a_line_budget`
- `crates/ripr/src/analysis/test_stub/tests.rs::logical_connective_names_the_inputs_that_split_and_from_or`
- `crates/ripr/src/analysis/test_stub/tests.rs::a_written_stub_that_names_the_whole_chain_is_kept`
- `crates/ripr/src/analysis/test_stub/tests.rs::quoted_code_leaves_its_comments_out`
- `crates/ripr/src/analysis/syntax/fn_signature/tests.rs::logical_chain_op_reads_the_outermost_connective_of_a_chain`
- `crates/ripr/src/analysis/test_stub/tests.rs::relational_boundary_over_receiver_state_names_the_receiver_state`
- `crates/ripr/src/analysis/syntax/fn_signature/tests.rs::single_logical_accepts_one_connective_and_refuses_chains`
- `crates/ripr/tests/agent_stub_at_disclosure.rs::off_line_predicate_note_precedes_the_grip_class_warning`
  (ordering pin; the grip warning wording it pins is the new reasoned
  form)

## Acceptance Examples

Second `--write` for the same seam, human output (excerpt):

```text
seam <id> is strongly_gripped: existing tests already discriminate it, so this stub is an optional scaffold for the location you named, not evidence of a missing discriminator
Stub already written at src/lib.rs:14 (existing inline module).
Run it: cargo test --manifest-path Cargo.toml clamp_to_boundary_test
```

Same run under `--json` (excerpt):

```json
{
  "schema_version": "0.2",
  "kind": "rust_test_stub",
  "state": "ready",
  "written": false,
  "already_present": true,
  "warnings": [
    "seam <id> is strongly_gripped: existing tests already discriminate it, so this stub is an optional scaffold for the location you named, not evidence of a missing discriminator"
  ]
}
```

A user test named `price_boundary_test` with different body
content still yields `test_name: "price_boundary_test_2"` and a
normal write.

While the stub's expected value is still an unfilled `todo!()`, the seam is
not `strongly_gripped` (#14810; `propagation_unknown` for this fixture), so
the same second `--write` prints no grip line and its `warnings` array is
empty:

```text
Stub already written at src/lib.rs:16 (existing inline module).
Run it: cargo test --manifest-path Cargo.toml clamp_to_boundary_test
```

With `weakly_gripped = "off"` in `ripr.toml`, a weakly gripped seam's stub
disclosure still reads `seam <id> is configured off for weakly_gripped
seams and is not included in agent results`.

## Non-Goals

- No change to the agent packet/brief omission vocabulary on the brief and
  packet surfaces themselves; those keep their own wording contract.
- No change to stub placement, selection, or refusal kinds.
- The `OutsideInlineTestRegion ... unparseable` attempt-terminal recovery
  text (a parse error in the agent's new test) lives in the edit-cage
  attempt authority, not the stub path; its missing fix-the-syntax hint is
  recorded in #8891 but intentionally not changed here.

## Implementation Mapping

- `crates/ripr/src/analysis/test_stub.rs` owns `RustTestStub` (new
  `already_present` field) and the detection: `rust_test_stub_for_target`
  renders the base-named function and `scope_contains_test_fn` compares it
  against the uniqueness scope modulo line endings before the
  `unique_test_name` suffix is honored.
- `crates/ripr/src/cli/commands/agent_stub.rs` owns the write gate (skip
  `write_test_stub` when `already_present`), the human "already written"
  line, the additive JSON `already_present` field, and
  `stub_grip_omission_reason`, which names the real reason for
  `strongly_gripped` and defers to the packet/brief wording only for
  classes a user severity actually disables.
- `crates/ripr/src/app/test_stub.rs` owns `focused_test_run_command`;
  `crates/ripr/src/cli/commands/agent.rs` prints it in the repair start.
- `crates/ripr/src/cli/help/agent.rs`, `docs/AGENT_WORKFLOWS.md`, and
  `docs/OUTPUT_SCHEMA.md` carry the user-visible contract text.

## Metrics

- `unit_test_pass_rate` on the registered tests.
