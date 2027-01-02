# Golden Output Changes

## Pending — go_source_roles (1)

Reason:
Pin the current CLI answer for the manifest-only input, a known gap against RIPR-SPEC-0414 tracked in #21757 (#6370).

Command:
`cargo xtask goldens bless go_source_roles --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
