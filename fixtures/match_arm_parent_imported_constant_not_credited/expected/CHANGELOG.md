# Golden Output Changes

## Pending — match_arm_parent_imported_constant_not_credited (1)

Reason:
RIPR-SPEC-0229: a bare test input that the parent module imports as a constant is not read as the variant under use super::* (#19659)

Command:
`cargo xtask goldens bless match_arm_parent_imported_constant_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
