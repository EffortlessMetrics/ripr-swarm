# Golden Output Changes

## Pending — python_reexport_receiver_control (1)

Reason:
RIPR-SPEC-0028 and RIPR-SPEC-0108 (#13988) pin an unshadowed Python re-export receiver at a changed predicate boundary.

Command:
`cargo xtask goldens bless python_reexport_receiver_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
