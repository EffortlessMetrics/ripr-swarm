# Golden Output Changes

## Pending — owner_result_plain_binding_control (1)

Reason:
RIPR-SPEC-0108: #17998 an owner-result binding rewritten before the assertion is not credited

Command:
`cargo xtask goldens bless owner_result_plain_binding_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — owner_result_plain_binding_control (2)

Reason:
RIPR-SPEC-0108: #17998 owner-result binding rewritten before the assertion

Command:
`cargo xtask goldens bless owner_result_plain_binding_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_result_plain_binding_control (3)

Reason:
RIPR-SPEC-0108: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless owner_result_plain_binding_control --reason "..."`

Updated:
- `expected/human.txt`
