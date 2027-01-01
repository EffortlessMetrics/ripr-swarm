# Golden Output Changes

## Pending — invisible_change_enum_cast_clamp (1)

Reason:
RIPR-SPEC-0197: a clamp on an enum receiver's cast is read at each asserted variant's discriminant (#17347)

Command:
`cargo xtask goldens bless invisible_change_enum_cast_clamp --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
