# Golden Output Changes

## Pending — typescript_typeof_member_guard_skipped_input (1)

Reason:
RIPR-SPEC-0243: A numeric own property skips the initial string arm.

Command:
`cargo xtask goldens bless typescript_typeof_member_guard_skipped_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
