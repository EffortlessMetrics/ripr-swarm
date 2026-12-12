# Golden Output Changes

## Pending — rust_err_variant_field_whole_equality (1)

Reason:
RIPR-SPEC-0225: exact equality on a wrapped variant literal (#17428)

Command:
`cargo xtask goldens bless rust_err_variant_field_whole_equality --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_err_variant_field_whole_equality (2)

Reason:
RIPR-SPEC-0225: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rust_err_variant_field_whole_equality --reason "..."`

Updated:
- `expected/human.txt`
