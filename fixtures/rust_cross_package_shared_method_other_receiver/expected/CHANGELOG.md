# Golden Output Changes

## Pending — rust_cross_package_shared_method_other_receiver (1)

Reason:
RIPR-SPEC-0407: cross-package typed receiver call with a shared method name (#17528)

Command:
`cargo xtask goldens bless rust_cross_package_shared_method_other_receiver --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_cross_package_shared_method_other_receiver (2)

Reason:
RIPR-SPEC-0407: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rust_cross_package_shared_method_other_receiver --reason "..."`

Updated:
- `expected/human.txt`
