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

## Pending — invisible_change_enum_cast_clamp (2)

Reason:
RIPR-SPEC-0108: history-sync join of public ripr 58944b24 with swarm main f50e3192 keeps the public oracle-identity reading (#17712)

Command:
`cargo xtask goldens bless invisible_change_enum_cast_clamp --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — invisible_change_enum_cast_clamp (3)

Reason:
RIPR-SPEC-0001: an assertion that holds the changed function's own value supplies the oracle identity again, as before the public history sync (#17712)

Command:
`cargo xtask goldens bless invisible_change_enum_cast_clamp --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
