# Golden Output Changes

## Pending — python_changed_text_repeated_by_test (1)

Reason:
RIPR-SPEC-0238: a changed word counts only where the test uses it alike (#21274)

Command:
`cargo xtask goldens bless python_changed_text_repeated_by_test --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
