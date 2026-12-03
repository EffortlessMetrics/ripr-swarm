# Golden Output Changes

## Pending — rust_operator_tuple_let_shadows_braced_struct (1)

Reason:
RIPR-SPEC-0001: a pattern binder named like a braced struct shadows its call spelling (#15801)

Command:
`cargo xtask goldens bless rust_operator_tuple_let_shadows_braced_struct --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_operator_tuple_let_shadows_braced_struct (2)

Reason:
RIPR-SPEC-0001: re-rendered on current main wording (#15336 legend and summary, inert-assertion text); classes unchanged

Command:
`cargo xtask goldens bless rust_operator_tuple_let_shadows_braced_struct --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_operator_tuple_let_shadows_braced_struct (3)

Reason:
the merged tree reports that it could not confirm that the related assertion
observes the changed expression, and says so for the discriminator stage. The
fixture's own contract holds: the test binds the changed type inside a tuple
pattern, so it runs the other trait impl and is related only by file, and
neither finding reads exposed.

Command:
`cargo xtask goldens bless rust_operator_tuple_let_shadows_braced_struct --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`
