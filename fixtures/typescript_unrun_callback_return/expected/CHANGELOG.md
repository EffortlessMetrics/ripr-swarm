# Golden Output Changes

## Pending — typescript_unrun_callback_return (1)

Reason:
RIPR-SPEC-0246 rule 13: #20152 a changed return inside a callback the test never runs reads weakly_exposed, not exposed

Command:
`cargo xtask goldens bless typescript_unrun_callback_return --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_unrun_callback_return (2)

Reason:
RIPR-SPEC-0246 rule 13: #20152 a changed return inside a callback the test never runs reads weakly_exposed, not exposed

Command:
`cargo xtask goldens bless typescript_unrun_callback_return --reason "..."`

Updated:
- `expected/human-full.txt`
