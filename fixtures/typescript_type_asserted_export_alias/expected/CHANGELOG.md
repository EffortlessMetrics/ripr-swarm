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
RIPR-SPEC-0122: strong-but-untied TypeScript weak finding shows as note and carries the untied_strong_oracle evidence fact; class unchanged (#19531)

Command:
`cargo xtask goldens bless typescript_type_asserted_export_alias --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_type_asserted_export_alias (4)

Reason:
RIPR-SPEC-0122: say ripr could not tell instead of claiming a gap (#20570)

Command:
`cargo xtask goldens bless typescript_type_asserted_export_alias --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
