# Golden Output Changes

## Pending — javascript_module_exports_body_return_exposed (1)

Reason:
RIPR-SPEC-0027 and RIPR-SPEC-0108: exposed control for an assigned function body under the #17788 header reading

The fixture input holds the post-edit source (re-blessed 2026-12-09).

Command:
`cargo xtask goldens bless javascript_module_exports_body_return_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_module_exports_body_return_exposed (2)

Reason:
RIPR-SPEC-0027: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless javascript_module_exports_body_return_exposed --reason "..."`

Updated:
- `expected/human.txt`
