# Golden Output Changes

## Pending — rust_match_arm_rebound_assert_eq (1)

Reason:
RIPR-SPEC-0229: record the Large arm and the local assertion macro that discards its comparison (#18471).

Command:
`cargo xtask goldens bless rust_match_arm_rebound_assert_eq --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
