# Golden Output Changes

## Pending — enum_cast_clamp_separating_variant_exposed (1)

Reason:
RIPR-SPEC-0197: a clamp on an enum receiver's cast is read at each asserted variant's discriminant (#17347)

Command:
`cargo xtask goldens bless enum_cast_clamp_separating_variant_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — enum_cast_clamp_separating_variant_exposed (2)

Reason:
RIPR-SPEC-0197: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless enum_cast_clamp_separating_variant_exposed --reason "..."`

Updated:
- `expected/human.txt`
