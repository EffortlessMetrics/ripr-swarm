# Golden Output Changes

## Pending — macro_argument_helper_fn_calls_owner (1)

Reason:
New control for RIPR-SPEC-0175 (#20180): an unrelated fn inside a macro argument must not withhold exposed.

Command:
`cargo xtask goldens bless macro_argument_helper_fn_calls_owner --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
