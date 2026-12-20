# Fixture: python_dead_branch_boundary_row

Spec: RIPR-SPEC-0238

Additional contract: #19737; RIPR-SPEC-0108 (honesty corpus).

## Given

`positive` changes `n > 0` to `n >= 0`. Its test asserts
`positive(5) is True` and writes `assert positive(0) is False` under
`if False:`. The real test passes before and after the edit, because the
call that passes the boundary input 0 never runs.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding is `weakly_exposed`: the call under `if False:` is no boundary
witness, so the boundary stays unmatched and `n == 0` is named as the
missing check.

```expected-classes
probe:pkg_checks.py:python_preview:2e81eb74 -> weakly_exposed
```

The finding carries one Direct repair card: `assert positive(5) is True`
is a strong oracle on `positive` itself, so the card names the missing
boundary input on the owner the test already observes.

## Must Not

- Count a call in a branch that never runs as a boundary witness.
- Infer a runtime mutation result from static evidence.
