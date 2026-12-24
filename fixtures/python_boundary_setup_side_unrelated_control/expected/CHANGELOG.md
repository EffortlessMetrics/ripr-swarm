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
RIPR-SPEC-0122: a patch-only (--diff, no --base) check names the missing base as the reason no gap-bound repair start is offered, instead of the Rust-only seam inventory or an incomplete packet (#17363)

Command:
`cargo xtask goldens bless python_boundary_setup_side_unrelated_control --reason "..."`

Updated:
- `expected/human.txt`
