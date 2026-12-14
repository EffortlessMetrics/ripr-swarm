# Golden Output Changes

## Pending — rust_unit_variant_tail_change_matches_control (1)

Reason:
RIPR-SPEC-0197 #15274: a file-local unit variant tail replaced by a sibling variant reaches the returned value; a pattern accepting both variants stays weak

Command:
`cargo xtask goldens bless rust_unit_variant_tail_change_matches_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_unit_variant_tail_change_matches_control (2)

Reason:
RIPR-SPEC-0197: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rust_unit_variant_tail_change_matches_control --reason "..."`

Updated:
- `expected/human.txt`
