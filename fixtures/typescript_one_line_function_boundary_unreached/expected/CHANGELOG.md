# Golden Output Changes

## Pending — typescript_one_line_function_boundary_unreached (1)

Reason:
RIPR-SPEC-0027: #17361 one-line function returned comparison is a predicate probe

Command:
`cargo xtask goldens bless typescript_one_line_function_boundary_unreached --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_one_line_function_boundary_unreached (2)

Reason:
RIPR-SPEC-0027: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless typescript_one_line_function_boundary_unreached --reason "..."`

Updated:
- `expected/human.txt`
