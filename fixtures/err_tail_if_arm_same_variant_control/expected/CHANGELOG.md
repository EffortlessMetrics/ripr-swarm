# Golden Output Changes

## Pending — err_tail_if_arm_same_variant_control (1)

Reason:
RIPR-SPEC-0197: initial golden for the #15274 guard-return, tail-if error arm and offset payload pins

Command:
`cargo xtask goldens bless err_tail_if_arm_same_variant_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`

## Pending — err_tail_if_arm_same_variant_control (2)

Reason:
RIPR-SPEC-0259: the next step and missing line no longer ask for an assertion the test already makes (#15274)

Command:
`cargo xtask goldens bless err_tail_if_arm_same_variant_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
