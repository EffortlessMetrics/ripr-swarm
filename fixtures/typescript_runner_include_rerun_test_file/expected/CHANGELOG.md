# Golden Output Changes

## Pending — typescript_runner_include_rerun_test_file (1)

Reason:
RIPR-SPEC-0095: #17404 a runner-named file that re-runs a test file is a test

Command:
`cargo xtask goldens bless typescript_runner_include_rerun_test_file --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_runner_include_rerun_test_file (2)

Reason:
RIPR-SPEC-0147: a test-only change names a verify-separately recovery, not a failure (#20835)

Command:
`cargo xtask goldens bless typescript_runner_include_rerun_test_file --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
