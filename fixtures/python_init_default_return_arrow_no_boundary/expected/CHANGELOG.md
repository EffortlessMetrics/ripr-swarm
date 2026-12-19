# Golden Output Changes

## Pending — python_init_default_return_arrow_no_boundary (2)

Reason:
RIPR-SPEC-0311: the generic no-repair-card reason no longer denies a Missing check the finding prints (#19532)

Command:
`cargo xtask goldens bless python_init_default_return_arrow_no_boundary --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_init_default_return_arrow_no_boundary (1)

Reason:
RIPR-SPEC-0028: new fixture for #17857 signature default has no boundary discriminator

Command:
`cargo xtask goldens bless python_init_default_return_arrow_no_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_init_default_return_arrow_no_boundary (2)

Reason:
RIPR-SPEC-0028: a Python finding a base would not start says it has no startable repair packet instead of pointing at --base (#17401)

Command:
`cargo xtask goldens bless python_init_default_return_arrow_no_boundary --reason "..."`

Updated:
- `expected/human.txt`
