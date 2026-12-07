# Golden Output Changes

## Pending — err_tuple_payload_integer_parameter_exact_pin (1)

Reason:
RIPR-SPEC-0197: #17227 call-free payload operands must be primitive integers

Command:
`cargo xtask goldens bless err_tuple_payload_integer_parameter_exact_pin --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — err_tuple_payload_integer_parameter_exact_pin (2)

Reason:
RIPR-SPEC-0197: formatting-only re-bless for PR #17185 (Evidence legend prints once after the top finding)

Command:
`cargo xtask goldens bless err_tuple_payload_integer_parameter_exact_pin --reason "..."`

Updated:
- `expected/human.txt`
