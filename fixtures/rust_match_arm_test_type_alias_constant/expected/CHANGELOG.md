# Golden Output Changes

## Pending — rust_match_arm_test_type_alias_constant (1)

Reason:
RIPR-SPEC-0229: #20056 new fixture; a test-side type alias named like the enum makes Kind::Beta a constant, so the changed arm reads weakly_exposed

Command:
`cargo xtask goldens bless rust_match_arm_test_type_alias_constant --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
