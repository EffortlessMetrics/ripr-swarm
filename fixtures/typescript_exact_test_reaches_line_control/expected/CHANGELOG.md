# Golden Output Changes

## Pending — typescript_exact_test_reaches_line_control (1)

Reason:
RIPR-SPEC-0243: a test that returns before the changed line does not run it (#21282)

Command:
`cargo xtask goldens bless typescript_exact_test_reaches_line_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
