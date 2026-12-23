# Golden Output Changes

## Pending — macro_argument_fn_shadows_owner (1)

Reason:
New case for RIPR-SPEC-0175 (#20180): a fn named like the owner declared inside a macro argument is what the call runs.

Command:
`cargo xtask goldens bless macro_argument_fn_shadows_owner --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
