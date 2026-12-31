# Golden output change: parser_formatted_input_provenance

Reason:
RIPR-SPEC-0158: the unresolved-boundary step no longer promises that literal inputs let ripr decide (#20570)

Command:
`cargo xtask goldens bless parser_formatted_input_provenance --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
