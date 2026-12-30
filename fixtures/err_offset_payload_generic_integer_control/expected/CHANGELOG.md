# Golden Output Changes

## Pending — err_offset_payload_generic_integer_control (1)

Reason:
RIPR-SPEC-0197: #15274 offset core names rebound by owner-scope generics refuse

Command:
`cargo xtask goldens bless err_offset_payload_generic_integer_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — err_offset_payload_generic_integer_control (2)

Reason:
RIPR-SPEC-0197: #17227 the call-free payload route now refuses a generic named u32, so propagation stays weak

Command:
`cargo xtask goldens bless err_offset_payload_generic_integer_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
