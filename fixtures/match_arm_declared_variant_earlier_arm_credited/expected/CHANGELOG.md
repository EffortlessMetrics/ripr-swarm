# Golden Output Changes

## Pending — match_arm_declared_variant_earlier_arm_credited (1)

Reason:
RIPR-SPEC-0229: a bare CamelCase constant pattern is not read as an enum variant by arm selection (#18857)

Command:
`cargo xtask goldens bless match_arm_declared_variant_earlier_arm_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
