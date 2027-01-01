# Fixture: python_normalizing_wrapper_type_only_absorbs

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

A pytest test compares `list(tail(2, (3, 2, 1))) == list((2, 1))`: both sides go through `list(...)`, so the comparison reads the elements of `tail`'s result, not its type. The shape comes from toolz's `itertoolz.tail` test (real-repo sweep, #17642).

## When

`tail` returns `tuple(seq[-n:])` instead of `seq[-n:]`. Only the container type changes, so the test passes before and after the edit.

## Then

One `weakly_exposed` finding: rule 30 reads the `list(...)` wrapper as a coarse projection for a container-type-only edit.

## Must Not

Read `list(tail(...)) == ...` as an exact pin on `tail`'s result and report the edit as `exposed`. Before #17642 it did, while the test passes on the edit.
