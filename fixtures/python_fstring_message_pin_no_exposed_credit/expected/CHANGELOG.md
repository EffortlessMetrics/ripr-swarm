# Golden Output Changes

## Pending — python_fstring_message_pin_no_exposed_credit (1)

Reason:
RIPR-SPEC-0108: an f-string raise-message edit under a non-discriminating match= pattern stays weakly_exposed (#17760)

Command:
`cargo xtask goldens bless python_fstring_message_pin_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
