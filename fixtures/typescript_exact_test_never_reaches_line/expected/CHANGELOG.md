# Golden Output Changes

## Pending — typescript_exact_test_never_reaches_line (1)

Reason:
RIPR-SPEC-0243: a test that returns before the changed line does not run it (#21282)

Command:
`cargo xtask goldens bless typescript_exact_test_never_reaches_line --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
