# Golden Output Changes

## Pending — rust_twin_collection_read_helper_built (1)

Reason:
RIPR-SPEC-0228: new helper/builder-built twin fixture (#18003)

Command:
`cargo xtask goldens bless rust_twin_collection_read_helper_built --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_twin_collection_read_helper_built (2)

Reason:
RIPR-SPEC-0228: diff.patch hunk header corrected to line 10, so the probe sits on the changed push (#18003 review)

Command:
`cargo xtask goldens bless rust_twin_collection_read_helper_built --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_twin_collection_read_helper_built (3)

Reason:
RIPR-SPEC-0228: block, if and match compared sides stay unexposed (#18413)

Command:
`cargo xtask goldens bless rust_twin_collection_read_helper_built --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`

## Pending — rust_twin_collection_read_helper_built (4)

Reason:
RIPR-SPEC-0228: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rust_twin_collection_read_helper_built --reason "..."`

Updated:
- `expected/human.txt`
