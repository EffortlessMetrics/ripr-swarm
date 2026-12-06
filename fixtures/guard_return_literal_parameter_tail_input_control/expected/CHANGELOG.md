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
