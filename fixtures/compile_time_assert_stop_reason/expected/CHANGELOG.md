# Golden Output Changes

## Pending — compile_time_assert_stop_reason (1)

Reason:
RIPR-SPEC-0002: #11547 a changed compile-time assertion reports stop reason compile_time_invariant instead of no_changed_rust_line

Command:
`cargo xtask goldens bless compile_time_assert_stop_reason --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — compile_time_assert_stop_reason (2)

Reason:
RIPR-SPEC-0002: #11547 review: compile_time_invariant next step names the target, features and cfg that include the assertion

Command:
`cargo xtask goldens bless compile_time_assert_stop_reason --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — compile_time_assert_stop_reason (3)

Reason:
RIPR-SPEC-0122: plain wording for the Evidence stage name and the stage and state legend in the check digest (#10692)

Command:
`cargo xtask goldens bless compile_time_assert_stop_reason --reason "..."`

Updated:
- `expected/human.txt`

## Pending — compile_time_assert_stop_reason (4)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless compile_time_assert_stop_reason --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — compile_time_assert_stop_reason (5)

Reason:
RIPR-SPEC-0002: #12040 a changed const named by a same-file compile-time assertion, and a changed continuation line of a multi-line assertion, report compile_time_invariant

Command:
`cargo xtask goldens bless compile_time_assert_stop_reason --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — compile_time_assert_stop_reason (6)

Reason:
RIPR-SPEC-0002: #12040 review: compile-time guard ignores qualified/shadowed/cfg-gated assertions; missing text no longer claims a violation

Command:
`cargo xtask goldens bless compile_time_assert_stop_reason --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — compile_time_assert_stop_reason (7)

Reason:
RIPR-SPEC-0002: #12040 review: a guarded assertion line with a ruled-out reach is withheld as unknown too

Command:
`cargo xtask goldens bless compile_time_assert_stop_reason --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — compile_time_assert_stop_reason (8)

Reason:
RIPR-SPEC-0411: merge main evidence_stages field into compile-time guard goldens

Command:
`cargo xtask goldens bless compile_time_assert_stop_reason --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — compile_time_assert_stop_reason (9)

Reason:
RIPR-SPEC-0122: a Hidden row whose long reason repeats the row above prints same as above (#14308)

Command:
`cargo xtask goldens bless compile_time_assert_stop_reason --reason "..."`

Updated:
- `expected/human.txt`

## Pending — compile_time_assert_stop_reason (10)

Reason:
RIPR-SPEC-0122: one blank line, not two, separates the More block from a trailing Note (#14318)

Command:
`cargo xtask goldens bless compile_time_assert_stop_reason --reason "..."`

Updated:
- `expected/human.txt`

## Pending — compile_time_assert_stop_reason (11)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless compile_time_assert_stop_reason --reason "..."`

Updated:
- `expected/human.txt`

## Pending — compile_time_assert_stop_reason (12)

Reason:
RIPR-SPEC-0002: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless compile_time_assert_stop_reason --reason "..."`

Updated:
- `expected/human.txt`

## Pending — compile_time_assert_stop_reason (13)

Reason:
RIPR-SPEC-0002: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless compile_time_assert_stop_reason --reason "..."`

Updated:
- `expected/human.txt`
