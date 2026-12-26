# Golden Output Changes

## Pending — match_arm_bare_input_constant_not_credited (1)

Reason:
RIPR-SPEC-0229: a bare CamelCase test input that is a constant is not read as an enum variant by arm selection (#19656)

Command:
`cargo xtask goldens bless match_arm_bare_input_constant_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_bare_input_constant_not_credited (2)

Reason:
RIPR-SPEC-0152: check JSON severity carries the shared effective severity (#17794)

Command:
`cargo xtask goldens bless match_arm_bare_input_constant_not_credited --reason "..."`

Updated:
- `expected/check.json`
