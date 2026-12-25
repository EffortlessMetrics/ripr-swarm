# Golden Output Changes

## Pending — python_reexport_receiver_shadow (1)

Reason:
RIPR-SPEC-0028 and RIPR-SPEC-0108 (#13988) pin a shadowed Python re-export receiver at a changed predicate boundary.

Command:
`cargo xtask goldens bless python_reexport_receiver_shadow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
