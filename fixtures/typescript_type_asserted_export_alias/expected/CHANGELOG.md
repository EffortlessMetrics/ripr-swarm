# Golden Output Changes

## Pending — typescript_type_asserted_export_alias (1)

Reason:
RIPR-SPEC-0095: #17395 type-asserted const export alias relates the owner

Command:
`cargo xtask goldens bless typescript_type_asserted_export_alias --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_type_asserted_export_alias (2)

Reason:
RIPR-SPEC-0095: #17395 the fixture's diff.patch now ends on its last context line, which the whitespace gate requires, so its recorded input digest changes; no finding changes

Command:
`cargo xtask goldens bless typescript_type_asserted_export_alias --reason "..."`

Updated:
- `expected/check.json`

## Pending — typescript_type_asserted_export_alias (3)

Reason:
RIPR-SPEC-0095: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless typescript_type_asserted_export_alias --reason "..."`

Updated:
- `expected/human.txt`
