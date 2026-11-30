# Golden Output Changes

## Pending — rust_return_value_whole_function_other_branch (1)

Reason:
RIPR-SPEC-0001: an unchanged threshold arm leaves the paired one-line return value weakly exposed

Command:
`cargo xtask goldens bless rust_return_value_whole_function_other_branch --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
