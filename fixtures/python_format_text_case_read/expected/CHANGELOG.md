# Golden Output Changes

## Pending — python_format_text_case_read (1)

Reason:
RIPR-SPEC-0238: One `exposed` finding: the assertion reads the case of the text.

Command:
`cargo xtask goldens bless python_format_text_case_read --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
