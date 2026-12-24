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
RIPR-SPEC-0005: #18636 the changed Err payload sits inside 'if amount > 1000' and the only test calls pay(0), so the repair-start refusal also names the missing test input that reaches the changed code

Command:
`cargo xtask goldens bless rust_multi_line_err_payload_sibling_pin --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_multi_line_err_payload_sibling_pin (3)

Reason:
RIPR-SPEC-0122: the no-related-test headline says in plain words that ripr found no test that checks the change (#12907)

Command:
`cargo xtask goldens bless rust_multi_line_err_payload_sibling_pin --reason "..."`

Updated:
- `expected/human.txt`
