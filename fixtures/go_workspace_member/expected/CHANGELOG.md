# Golden Output Changes

## Pending — go_workspace_member (1)

Reason:
Pin the current CLI answer for the manifest-only input, a known gap against RIPR-SPEC-0414 tracked in #21757 (#6370).

Command:
`cargo xtask goldens bless go_workspace_member --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
