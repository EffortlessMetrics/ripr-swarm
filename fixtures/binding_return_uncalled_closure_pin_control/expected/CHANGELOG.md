# Golden Output Changes

## Pending — binding_return_uncalled_closure_pin_control (1)

Reason:
RIPR-SPEC-0357: a binding-return pin that never runs is not evaluated (#18859)

Command:
`cargo xtask goldens bless binding_return_uncalled_closure_pin_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
