# Golden Output Changes

## Pending — rust_owner_return_pin_shadowed_vec_macro (1)

Reason:
RIPR-SPEC-0197: #6900 a crate's own vec shadow in the owner body leaves the return pin unconfirmed

Command:
`cargo xtask goldens bless rust_owner_return_pin_shadowed_vec_macro --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_owner_return_pin_shadowed_vec_macro (2)

Reason:
RIPR-SPEC-0197: add the full human projection the honesty corpus reads

Command:
`cargo xtask goldens bless rust_owner_return_pin_shadowed_vec_macro --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_owner_return_pin_shadowed_vec_macro (3)

Reason:
RIPR-SPEC-0122: no stub block when repair finds the bound seam gripped whole (#19534)

Command:
`cargo xtask goldens bless rust_owner_return_pin_shadowed_vec_macro --reason "..."`

Updated:
- `expected/human.txt`
