# Golden Output Changes

## Pending — err_else_if_final_arm_exact_pin (1)

Reason:
RIPR-SPEC-0197: else-if chain error arm owner pin (#15274)

Command:
`cargo xtask goldens bless err_else_if_final_arm_exact_pin --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — err_else_if_final_arm_exact_pin (2)

Reason:
RIPR-SPEC-0197: recapture after #17185 moved the evidence legend

Command:
`cargo xtask goldens bless err_else_if_final_arm_exact_pin --reason "..."`

Updated:
- `expected/human.txt`

## Pending — err_else_if_final_arm_exact_pin (3)

Reason:
RIPR-SPEC-0197: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless err_else_if_final_arm_exact_pin --reason "..."`

Updated:
- `expected/human.txt`
