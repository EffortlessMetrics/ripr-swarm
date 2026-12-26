# Golden Output Changes

## Pending — match_arm_deref_scrutinee_constant_not_credited (1)

Reason:
RIPR-SPEC-0229: a dereferenced parameter match scrutinee is selected like a plain parameter, so a test-side constant named like a variant does not credit the arm (#19663)

Command:
`cargo xtask goldens bless match_arm_deref_scrutinee_constant_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
