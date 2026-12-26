# Constructor returning a sibling namesake

Spec: RIPR-SPEC-0197

## Given

A factory on the local `String` type returns `crate::sibling::String`, which
re-exports the standard string. The integration test calls `contains` on the
returned value. The local type also declares a method named `contains`.

## When

The diff changes the comparison in the private helper used by the local
method. The test passes on both sides of that edit.

## Then

The helper has no static test path. The paired control in
`pub_api_method_entry_reach.rs` returns `crate::String` from the factory.
Its assertion fails after the edit and retains its `helper_owner_call` relation
under RIPR-SPEC-0159.

## Must Not

Credit the integration test as reaching the local helper through the standard
string's method (#17150).
