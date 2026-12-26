# Golden Output Changes

## Pending — rust_variant_field_pattern_renamed_builder_control (1)

Reason:
RIPR-SPEC-0225: a renamed variant counts as one more production source of its values (#17873)

Command:
`cargo xtask goldens bless rust_variant_field_pattern_renamed_builder_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`

## Pending — rust_variant_field_pattern_renamed_builder_control (2)

Reason:
RIPR-SPEC-0225: input_identity follows the trimmed diff.patch (blank context line at EOF removed); findings unchanged

Command:
`cargo xtask goldens bless rust_variant_field_pattern_renamed_builder_control --reason "..."`

Updated:
- `expected/check.json` (input_identity only)
