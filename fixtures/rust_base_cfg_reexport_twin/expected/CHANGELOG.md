# Golden Output Changes

## Pending — rust_base_cfg_reexport_twin (1)

Reason:
RIPR-SPEC-0197: pin propagation on a re-export with a base-only cfg twin (#16158)

Command:
`cargo xtask goldens bless rust_base_cfg_reexport_twin --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_base_cfg_reexport_twin (2)

Reason:
RIPR-SPEC-0197: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rust_base_cfg_reexport_twin --reason "..."`

Updated:
- `expected/human.txt`
