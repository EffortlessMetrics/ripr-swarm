# Golden Output Changes

## Pending — javascript_cjs_different_class_value (1)

Reason:
RIPR-SPEC-0243: withhold class reach when the named CommonJS export binds a different declaration (#18258)

Command:
`cargo xtask goldens bless javascript_cjs_different_class_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — javascript_cjs_different_class_value (2)

Reason:
RIPR-SPEC-0243: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless javascript_cjs_different_class_value --reason "..."`

Updated:
- `expected/human.txt`
