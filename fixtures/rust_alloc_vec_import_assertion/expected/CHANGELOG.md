# Golden Output Changes

## Pending — rust_alloc_vec_import_assertion (1)

Reason:
RIPR-SPEC-0197: a test module's use alloc::vec; import keeps assert_eq! credited (#15263)

Command:
`cargo xtask goldens bless rust_alloc_vec_import_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_alloc_vec_import_assertion (2)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless rust_alloc_vec_import_assertion --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_alloc_vec_import_assertion (3)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless rust_alloc_vec_import_assertion --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_alloc_vec_import_assertion (4)

Reason:
RIPR-SPEC-0318: the fixture input root sits below the checkout's Git top-level, where the repair attempt refuses, so check names the top-level instead of printing a start (#16428, #16498)

Command:
`cargo xtask goldens bless rust_alloc_vec_import_assertion --reason "..."`

Updated:
- `expected/human.txt`
