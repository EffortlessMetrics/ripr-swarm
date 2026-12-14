# Golden Output Changes

## Pending — rust_let_bound_assertion_macro (1)

Reason:
RIPR-SPEC-0120: same-file let-bound assertion wrappers report unproven admission without changing the verdict (#17945)

Command:
`cargo xtask goldens bless rust_let_bound_assertion_macro --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_let_bound_assertion_macro (2)

Reason:
RIPR-SPEC-0120: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rust_let_bound_assertion_macro --reason "..."`

Updated:
- `expected/human.txt`
