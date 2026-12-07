# Golden Output Changes

## Pending — guard_return_literal_parameter_tail_input_control (1)

Reason:
RIPR-SPEC-0197: initial golden for the #15274 guard-return, tail-if error arm and offset payload pins

Command:
`cargo xtask goldens bless guard_return_literal_parameter_tail_input_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — guard_return_literal_parameter_tail_input_control (2)

Reason:
RIPR-SPEC-0318: #17180 withholds the repair start below the Git top-level; this fixture was blessed before it

Command:
`cargo xtask goldens bless guard_return_literal_parameter_tail_input_control --reason "..."`

Updated:
- `expected/human.txt`

## Pending — guard_return_literal_parameter_tail_input_control (3)

Reason:
RIPR-SPEC-0197: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge e38fcc5615e033a138a8ac1383232c29258a6900; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47789628079); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge e38fcc56

Command:
`cargo xtask goldens bless guard_return_literal_parameter_tail_input_control --reason "..."`

Updated:
- `expected/human.txt`
