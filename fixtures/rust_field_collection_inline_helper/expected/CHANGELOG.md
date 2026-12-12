# Golden Output Changes

## Pending — rust_field_collection_inline_helper (1)

Reason:
RIPR-SPEC-0228: withhold credit when the inline comparison helper also runs the changed owner

Command:
`cargo xtask goldens bless rust_field_collection_inline_helper --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
