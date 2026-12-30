# Golden Output Changes

## Pending — return_value_helper_guard_unentered (1)

Reason:
RIPR-SPEC-0197: #18353 a guard through a local helper the test input leaves false reads weakly_exposed

Command:
`cargo xtask goldens bless return_value_helper_guard_unentered --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
