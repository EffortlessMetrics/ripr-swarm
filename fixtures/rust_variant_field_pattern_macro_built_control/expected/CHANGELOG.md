# Golden Output Changes

## Pending — rust_variant_field_pattern_macro_built_control (1)

Reason:
RIPR-SPEC-0225: a macro that builds a variant from its name counts as one more production source (#18242)

Command:
`cargo xtask goldens bless rust_variant_field_pattern_macro_built_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
