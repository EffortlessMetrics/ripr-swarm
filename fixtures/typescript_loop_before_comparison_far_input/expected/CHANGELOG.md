# Golden Output Changes

## Pending — typescript_loop_before_comparison_far_input (1)

Reason:
RIPR-SPEC-0246: a loop header that only reads a parameter does not assign it (#21365)

Command:
`cargo xtask goldens bless typescript_loop_before_comparison_far_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
