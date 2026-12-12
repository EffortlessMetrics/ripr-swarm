# Golden Output Changes

## Pending — rstest_case_expected_literal_column (1)

Reason:
RIPR-SPEC-0197: #17876 literal column control

Command:
`cargo xtask goldens bless rstest_case_expected_literal_column --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rstest_case_expected_literal_column (2)

Reason:
RIPR-SPEC-0197: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rstest_case_expected_literal_column --reason "..."`

Updated:
- `expected/human.txt`
