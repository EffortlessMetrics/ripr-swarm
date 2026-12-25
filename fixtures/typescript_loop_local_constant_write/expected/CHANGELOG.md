# Golden Output Changes

## Pending — typescript_loop_local_constant_write (1)

Reason:
RIPR-SPEC-0098: #20851 a constant written to a local in a loop branch is not observed by the result

Command:
`cargo xtask goldens bless typescript_loop_local_constant_write --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_loop_local_constant_write (2)

Reason:
RIPR-SPEC-0243: both versions are run on the tested input (#20851, #20891)

Command:
`cargo xtask goldens bless typescript_loop_local_constant_write --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
