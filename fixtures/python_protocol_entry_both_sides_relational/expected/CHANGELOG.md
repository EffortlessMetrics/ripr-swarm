# Golden Output Changes

## Pending — python_protocol_entry_both_sides_relational (1)

Reason:
RIPR-SPEC-0238: a builtin protocol entry on the owner class on both sides relates the dunder to itself (#17849)

Command:
`cargo xtask goldens bless python_protocol_entry_both_sides_relational --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_protocol_entry_both_sides_relational (2)

Reason:
RIPR-SPEC-0122: patch-only --diff check names the missing base for a gap-bound start (#17584 after fixture landed)

Command:
`cargo xtask goldens bless python_protocol_entry_both_sides_relational --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_protocol_entry_both_sides_relational (3)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`
