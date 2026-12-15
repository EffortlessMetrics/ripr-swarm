# Golden Output Changes

## Pending — python_boundary_setup_side_unrelated_control (1)

Reason:
RIPR-SPEC-0028: #18246 setup-side boundary input fixture

Command:
`cargo xtask goldens bless python_boundary_setup_side_unrelated_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_boundary_setup_side_unrelated_control (2)

Reason:
RIPR-SPEC-0028: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless python_boundary_setup_side_unrelated_control --reason "..."`

Updated:
- `expected/human.txt`
