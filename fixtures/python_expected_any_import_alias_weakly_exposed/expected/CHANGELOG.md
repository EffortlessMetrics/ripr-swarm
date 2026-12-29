# Golden Output Changes

## Pending — python_expected_any_import_alias_weakly_exposed (1)

Reason:
RIPR-SPEC-0238: #17967 over-credit fixtures

Command:
`cargo xtask goldens bless python_expected_any_import_alias_weakly_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_expected_any_import_alias_weakly_exposed (2)

Reason:
RIPR-SPEC-0122: a patch-only (--diff, no --base) check names the missing base as the reason no gap-bound repair start is offered, instead of the Rust-only seam inventory or an incomplete packet (#17363)

Command:
`cargo xtask goldens bless python_expected_any_import_alias_weakly_exposed --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_expected_any_import_alias_weakly_exposed (3)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`
