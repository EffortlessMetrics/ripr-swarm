# Golden Output Changes

## Pending — typescript_one_line_comparison_boundary_input_exposed (1)

Reason:
RIPR-SPEC-0108: one-line comparison at the boundary input stays exposed (#17361, #17412)

Command:
`cargo xtask goldens bless typescript_one_line_comparison_boundary_input_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_one_line_comparison_boundary_input_exposed (2)

Reason:
RIPR-SPEC-0108: re-bless after #17433 reads the one-line returned comparison as a predicate; still exposed at the boundary input (#17361, #17412)

Command:
`cargo xtask goldens bless typescript_one_line_comparison_boundary_input_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_one_line_comparison_boundary_input_exposed (3)

Reason:
RIPR-SPEC-0108: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless typescript_one_line_comparison_boundary_input_exposed --reason "..."`

Updated:
- `expected/human.txt`
