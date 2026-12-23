# Golden Output Changes

## Pending — rust_effect_receiver_other_type_same_field_projection (1)

Reason:
RIPR-SPEC-0094: #19159 a same-named field on another value confirms no receiver write, other_type_same_field_projection

Command:
`cargo xtask goldens bless rust_effect_receiver_other_type_same_field_projection --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_effect_receiver_other_type_same_field_projection (2)

Reason:
RIPR-SPEC-0094: #19159 add the full human projection the honesty corpus reads, other_type_same_field_projection

Command:
`cargo xtask goldens bless rust_effect_receiver_other_type_same_field_projection --reason "..."`

Updated:
- `expected/human-full.txt`
