# Golden Output Changes

## Pending — rstest_case_expected_rebound_from_owner (1)

Reason:
RIPR-SPEC-0197: #17876 rebound expected control

Command:
`cargo xtask goldens bless rstest_case_expected_rebound_from_owner --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rstest_case_expected_rebound_from_owner (2)

Reason:
RIPR-SPEC-0197: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rstest_case_expected_rebound_from_owner --reason "..."`

Updated:
- `expected/human.txt`
