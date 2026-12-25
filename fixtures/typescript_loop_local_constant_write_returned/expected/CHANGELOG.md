# Golden Output Changes

## Pending — typescript_loop_local_constant_write_returned (1)

Reason:
RIPR-SPEC-0098: #20851 a constant written to a local in a loop branch is credited only when it is the whole result

Command:
`cargo xtask goldens bless typescript_loop_local_constant_write_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
