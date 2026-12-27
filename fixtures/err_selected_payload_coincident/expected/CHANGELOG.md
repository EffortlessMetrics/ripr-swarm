# Golden Output Changes

## Pending — err_selected_payload_coincident (1)

Reason:
RIPR-SPEC-0197 #17309 compare selected tuple error payloads at the asserted call

Command:
`cargo xtask goldens bless err_selected_payload_coincident --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — err_selected_payload_coincident (2)

Reason:
RIPR-SPEC-0122: default human digest plain-words the error-path missing entry (no exact error variant assertion); JSON and human-full keep the classifier wording

Command:
`cargo xtask goldens bless err_selected_payload_coincident --reason "..."`

Updated:
- `expected/human.txt`

## Pending — err_selected_payload_coincident (3)

Reason:
RIPR-SPEC-0259: the next step no longer asks for an error assertion the test already makes (#15274)

Command:
`cargo xtask goldens bless err_selected_payload_coincident --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
