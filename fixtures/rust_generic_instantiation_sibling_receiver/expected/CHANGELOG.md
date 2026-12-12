# Golden Output Changes

## Pending — rust_generic_instantiation_sibling_receiver (1)

Reason:
RIPR-SPEC-0001: #17959 a receiver of another generic instantiation is not an owner call

Command:
`cargo xtask goldens bless rust_generic_instantiation_sibling_receiver --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_generic_instantiation_sibling_receiver (2)

Reason:
RIPR-SPEC-0001: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rust_generic_instantiation_sibling_receiver --reason "..."`

Updated:
- `expected/human.txt`
