# Golden Output Changes

## Pending — rust_trait_default_override_library_alias_path (1)

Reason:
RIPR-SPEC-0108: honesty pair for a merged trait-default override receiver fix (#17315)

Command:
`cargo xtask goldens bless rust_trait_default_override_library_alias_path --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_trait_default_override_library_alias_path (2)

Reason:
RIPR-SPEC-0108: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rust_trait_default_override_library_alias_path --reason "..."`

Updated:
- `expected/human.txt`
