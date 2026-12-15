# Golden Output Changes

## Pending — rust_effect_receiver_free_fn_writes_projected_field (1)

Reason:
RIPR-SPEC-0094: #6753 receiver-lending free function effect, free_fn_writes_projected_field

Command:
`cargo xtask goldens bless rust_effect_receiver_free_fn_writes_projected_field --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_effect_receiver_free_fn_writes_projected_field (2)

Reason:
RIPR-SPEC-0094: #6753 add the full human projection the honesty corpus reads, free_fn_writes_projected_field

Command:
`cargo xtask goldens bless rust_effect_receiver_free_fn_writes_projected_field --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_effect_receiver_free_fn_writes_projected_field (3)

Reason:
RIPR-SPEC-0094: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rust_effect_receiver_free_fn_writes_projected_field --reason "..."`

Updated:
- `expected/human.txt`
