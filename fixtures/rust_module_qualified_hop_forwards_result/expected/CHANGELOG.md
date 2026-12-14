# Golden Output Changes

## Pending — rust_module_qualified_hop_forwards_result (1)

Reason:
RIPR-SPEC-0159: #5330 module-qualified hop forwards an exact tail call

Command:
`cargo xtask goldens bless rust_module_qualified_hop_forwards_result --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_module_qualified_hop_forwards_result (2)

Reason:
RIPR-SPEC-0159: #5330 module-qualified tail forwarding fixture

Command:
`cargo xtask goldens bless rust_module_qualified_hop_forwards_result --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_module_qualified_hop_forwards_result (3)

Reason:
RIPR-SPEC-0159: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rust_module_qualified_hop_forwards_result --reason "..."`

Updated:
- `expected/human.txt`
