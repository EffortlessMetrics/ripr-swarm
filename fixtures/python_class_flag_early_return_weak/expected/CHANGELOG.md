# Golden Output Changes

## Pending — python_class_flag_early_return_weak (1)

Reason:
RIPR-SPEC-0238: an assertion after an early return the test always takes is not read (#18853)

Command:
`cargo xtask goldens bless python_class_flag_early_return_weak --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_class_flag_early_return_weak (2)

Reason:
RIPR-SPEC-0122: a patch-only (--diff, no --base) check names the missing base as the reason no gap-bound repair start is offered, instead of the Rust-only seam inventory or an incomplete packet (#17363)

Command:
`cargo xtask goldens bless python_class_flag_early_return_weak --reason "..."`

Updated:
- `expected/human.txt`
