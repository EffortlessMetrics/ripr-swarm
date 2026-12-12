# Golden Output Changes

## Pending — rust_multi_line_err_payload_sibling_pin (1)

Reason:
RIPR-SPEC-0106: a payload edit on a multi-line Err payload line binds its variant through the enclosing construction (#18602)

Command:
`cargo xtask goldens bless rust_multi_line_err_payload_sibling_pin --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_multi_line_err_payload_sibling_pin (2)

Reason:
RIPR-SPEC-0122: formatting-only re-bless; the no-related-test headline says it in plain words (#12907)

Command:
`cargo xtask goldens bless rust_multi_line_err_payload_sibling_pin --reason "..."`

Updated:
- `expected/human.txt`
