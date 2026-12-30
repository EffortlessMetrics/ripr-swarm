# Fixture: go_subtest_registration

Spec: RIPR-SPEC-0414

## Given

`TestExact` registers a child named `outer case` and a nested child named
`x.[a]+`. Their selector components are `outer_case` and the literal
`x.[a]+`. A same-named receiver shadowed by `fake{}` calls a different
method and registers no child.

`TestNames/scope` contains eight distinct registration occurrences. The
three whitespace and underscore spellings collide after normalization.
The numbered suffix, empty name, slash, nonprinting byte and call to
`Name()` also require parent-level retrieval under the bounded Go
contract. The patch changes the computed name to collide with a sibling.

## When

Run `cargo xtask fixtures go_subtest_registration` for the ordinary CLI
and `cargo test -p ripr --test go_owner_contract subtest_registration`
for the source answer key. Both use the retained inputs without invoking Go.

## Then

The source key pins the receiver binding, call, name and callback byte ranges.
Parent indexes are zero-based within each top-level test's registration list.
The scope parent is the narrowest exact retrieval target for the eight
ambiguous children. The default CLI reports one unsupported changed Go file,
incomplete analysis and zero findings.

## Must Not

Turn distinct source occurrences into inferred exact runtime names. Giving
either colliding child an exact component, changing the fallback to the
top-level test, or registering the shadowed call must fail. A registration
supplies no execution or oracle credit.
