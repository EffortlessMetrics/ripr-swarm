# Golden Output Changes

## Pending — rust_effect_receiver_same_named_module_free_fns_projection (1)

Reason:
RIPR-SPEC-0094: #6753 receiver-lending free function effect, same_named_module_free_fns_projection

Command:
`cargo xtask goldens bless rust_effect_receiver_same_named_module_free_fns_projection --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_effect_receiver_same_named_module_free_fns_projection (2)

Reason:
RIPR-SPEC-0094: #6753 add the full human projection the honesty corpus reads, same_named_module_free_fns_projection

Command:
`cargo xtask goldens bless rust_effect_receiver_same_named_module_free_fns_projection --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_effect_receiver_same_named_module_free_fns_projection (3)

Reason:
RIPR-SPEC-0094: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rust_effect_receiver_same_named_module_free_fns_projection --reason "..."`

Updated:
- `expected/human.txt`
