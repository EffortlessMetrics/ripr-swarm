# Fixture: go_result_slots

Spec: RIPR-SPEC-0414

## Given

`Resolve` returns a named pointer and a named error. Cases 0 and 1 both
used to return `nil, nil`. Only the second slot of case 1 changes. Its new
sentinel name also appears in a package declaration.

## When

Run `cargo xtask fixtures go_result_slots` for the CLI and
`cargo test -p ripr --test go_owner_contract result_slots` for the source key.

## Then

The pointer in slot 0 is an ordinary result even when it is nil. Slot 1
is the error. Only `TestLimit` observes the changed case. The key pins
both result declarations, each arm, each returned expression, the calls
and the old and new error sites. The default arm supplies no exact case
expression. The default CLI reports an incomplete Go change.

## Must Not

Give credit to case 0 for touching the same return positions. Treating the
nil pointer as an error, pointing at the declaration of `ErrLimit`, or
borrowing the default arm's return span must fail the source contract.
Fixture checks read the pinned sources without invoking a Go toolchain.
