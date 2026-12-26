# Golden Output Changes

## Pending — python_forwarded_param_dropped (1)

Reason:
RIPR-SPEC-0028: #17976 forwarded-parameter drop fixture

Command:
`cargo xtask goldens bless python_forwarded_param_dropped --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_forwarded_param_dropped (2)

Reason:
RIPR-SPEC-0028: #17976 soften the forwarded-default reason text

Command:
`cargo xtask goldens bless python_forwarded_param_dropped --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_forwarded_param_dropped (3)

Reason:
RIPR-SPEC-0028: #17976 review: finding text true for both a dropped and a None-replaced forward

Command:
`cargo xtask goldens bless python_forwarded_param_dropped --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_forwarded_param_dropped (4)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`
