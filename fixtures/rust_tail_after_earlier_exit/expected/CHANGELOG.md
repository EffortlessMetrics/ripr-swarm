# Golden Output Changes

## Pending — rust_tail_after_earlier_exit (1)

Reason:
RIPR-SPEC-0164: a pin whose call takes an earlier return does not confirm a later changed return line (#20277)

Command:
`cargo xtask goldens bless rust_tail_after_earlier_exit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
