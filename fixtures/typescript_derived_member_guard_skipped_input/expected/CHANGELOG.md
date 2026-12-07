# Golden Output Changes

## Pending — typescript_derived_member_guard_skipped_input (1)

Reason:
RIPR-SPEC-0243: a derived local read after inert declarations skips the string arm (#15261)

Command:
`cargo xtask goldens bless typescript_derived_member_guard_skipped_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
