# Golden Output Changes

## Pending — rust_variant_field_pattern_macro_unrelated_credited (1)

Reason:
RIPR-SPEC-0225: a macro that builds a variant from its name counts as one more production source (#18242)

Command:
`cargo xtask goldens bless rust_variant_field_pattern_macro_unrelated_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_variant_field_pattern_macro_unrelated_credited (2)

Reason:
RIPR-SPEC-0225: drop the trailing blank context line from the fixture diff (git diff --check)

Command:
`cargo xtask goldens bless rust_variant_field_pattern_macro_unrelated_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
