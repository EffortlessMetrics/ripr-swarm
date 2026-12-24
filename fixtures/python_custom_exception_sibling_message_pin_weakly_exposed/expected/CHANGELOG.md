# Golden Output Changes

## Pending — python_custom_exception_sibling_message_pin_weakly_exposed (1)

Reason:
RIPR-SPEC-0238: #17973 over-credit fixtures

Command:
`cargo xtask goldens bless python_custom_exception_sibling_message_pin_weakly_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_custom_exception_sibling_message_pin_weakly_exposed (2)

Reason:
RIPR-SPEC-0238: the sibling test input is one main's exit reading cannot evaluate, so the fixture isolates the sibling-message rule (#17973)

Command:
`cargo xtask goldens bless python_custom_exception_sibling_message_pin_weakly_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
