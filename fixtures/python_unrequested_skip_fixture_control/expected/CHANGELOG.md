# Golden Output Changes

## Pending — python_unrequested_skip_fixture_control (1)

Reason:
RIPR-SPEC-0238: #17964 skip raised in a fixture or setup hook

Command:
`cargo xtask goldens bless python_unrequested_skip_fixture_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_unrequested_skip_fixture_control (2)

Reason:
RIPR-SPEC-0238: a skip raised by a fixture or setup hook reads as test_activation_unresolved (#17964, #19342)

Command:
`cargo xtask goldens bless python_unrequested_skip_fixture_control --reason "..."`

Updated:
- `expected/human.txt`
