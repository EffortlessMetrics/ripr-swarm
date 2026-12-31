# Golden Output Changes

## Pending — python_conditional_def_skipped_by_conftest (1)

Reason:
RIPR-SPEC-0028: a definition that may not exist is credited only by a test that nothing outside it can skip (#20409)

Command:
`cargo xtask goldens bless python_conditional_def_skipped_by_conftest --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
