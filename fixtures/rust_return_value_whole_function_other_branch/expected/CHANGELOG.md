# Golden Output Changes

## Pending — rust_return_value_whole_function_other_branch (1)

Reason:
RIPR-SPEC-0001: an unchanged threshold arm leaves the paired one-line return value weakly exposed

Command:
`cargo xtask goldens bless rust_return_value_whole_function_other_branch --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_return_value_whole_function_other_branch (2)

Reason:
RIPR-SPEC-0001: main's --legend pointer replaced the inline stage legend after this fixture was qualified

Command:
`cargo xtask goldens bless rust_return_value_whole_function_other_branch --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_return_value_whole_function_other_branch (3)

Reason:
RIPR-SPEC-0001: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rust_return_value_whole_function_other_branch --reason "..."`

Updated:
- `expected/human.txt`
