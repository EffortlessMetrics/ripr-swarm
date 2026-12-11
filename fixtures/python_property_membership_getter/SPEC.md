# Fixture: python_property_membership_getter

Spec: RIPR-SPEC-0238

## Given

A plain builtin `@property` getter, `Response.is_redirect`, that tests
`self.status_code` against a literal collection. The class stores its one
constructor argument in `status_code`. The retained test reads the property of
`Response(302)` and `Response(200)`; no test constructs `Response(308)`.

## When

The diff adds `308` to the collection. The fixture input is the after-edit tree;
its retained tests are unchanged.

## Then

The changed owner has one `weakly_exposed` finding that names the missing case
`self.status_code == 308` instead of `static_unknown` with a
`decorator_indirection` limit. pytest passes on both versions, although
`Response(308).is_redirect` is `False` before the edit and `True` after (#15490).

## Must Not

Promote the changed owner to `exposed` without a test that constructs a
`Response` with `308`, report a clean result, or leave the finding without a
row. RIPR-SPEC-0108 independently enforces the finding count, weak class, owner
and `must_not_promote`, even if generated goldens are re-blessed.
