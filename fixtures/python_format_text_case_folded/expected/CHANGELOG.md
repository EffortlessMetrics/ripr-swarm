# Golden Output Changes

## Pending — python_format_text_case_folded (1)

Reason:
RIPR-SPEC-0238: One `weakly_exposed` finding: rule 30 reads the case folder as a coarse projection of an edit to the text of a format string.

Command:
`cargo xtask goldens bless python_format_text_case_folded --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
