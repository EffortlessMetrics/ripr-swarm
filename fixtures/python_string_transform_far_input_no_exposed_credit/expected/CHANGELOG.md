# Golden Output Changes

## Pending — python_string_transform_far_input_no_exposed_credit (1)

Reason:
RIPR-SPEC-0028: #17798 a changed string literal in a method chain no related input separates reads weakly_exposed; one separating input keeps it exposed

Command:
`cargo xtask goldens bless python_string_transform_far_input_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_string_transform_far_input_no_exposed_credit (2)

Reason:
RIPR-SPEC-0028: #17798 add the human-full surface the honesty corpus reads

Command:
`cargo xtask goldens bless python_string_transform_far_input_no_exposed_credit --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_string_transform_far_input_no_exposed_credit (3)

Reason:
RIPR-SPEC-0122: a patch-only (--diff, no --base) check names the missing base as the reason no gap-bound repair start is offered, instead of the Rust-only seam inventory or an incomplete packet (#17363)

Command:
`cargo xtask goldens bless python_string_transform_far_input_no_exposed_credit --reason "..."`

Updated:
- `expected/human.txt`
