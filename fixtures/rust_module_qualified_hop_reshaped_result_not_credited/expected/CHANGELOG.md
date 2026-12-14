# Golden Output Changes

## Pending — rust_module_qualified_hop_reshaped_result_not_credited (1)

Reason:
RIPR-SPEC-0159: #5330 reshaped qualified tail stays unforwarded

Command:
`cargo xtask goldens bless rust_module_qualified_hop_reshaped_result_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_module_qualified_hop_reshaped_result_not_credited (2)

Reason:
RIPR-SPEC-0159: #5330 module-qualified tail forwarding fixture

Command:
`cargo xtask goldens bless rust_module_qualified_hop_reshaped_result_not_credited --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_module_qualified_hop_reshaped_result_not_credited (3)

Reason:
RIPR-SPEC-0159: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rust_module_qualified_hop_reshaped_result_not_credited --reason "..."`

Updated:
- `expected/human.txt`
