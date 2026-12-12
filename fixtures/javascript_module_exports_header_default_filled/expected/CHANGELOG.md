# Golden Output Changes

## Pending — javascript_module_exports_header_default_filled (1)

Reason:
RIPR-SPEC-0027 and RIPR-SPEC-0108: an assigned function header reads as its declaration, with an exposed body control (#17788)

Command:
`cargo xtask goldens bless javascript_module_exports_header_default_filled --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_module_exports_header_default_filled (2)

Reason:
RIPR-SPEC-0027: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless javascript_module_exports_header_default_filled --reason "..."`

Updated:
- `expected/human.txt`
