# Golden Output Changes

## Pending — typescript_runner_include_test_file (1)

Reason:
RIPR-SPEC-0095: #17394 runner include patterns name test files

Command:
`cargo xtask goldens bless typescript_runner_include_test_file --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_runner_include_test_file (2)

Reason:
RIPR-SPEC-0095: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless typescript_runner_include_test_file --reason "..."`

Updated:
- `expected/human.txt`
