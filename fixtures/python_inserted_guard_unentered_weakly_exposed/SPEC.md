# Fixture: python_inserted_guard_unentered_weakly_exposed

Spec: RIPR-SPEC-0260

## Given

`expand` gains `if not arg: continue` at the top of its loop, the shape of the pallets/click `_expand_args` edit in #11739. The only test asserts `expand(["a", "b"]) == ["A", "B"]`. No word is empty, so the new arm never runs and the test passes with and without the two lines.

## When

`cargo xtask fixtures python_inserted_guard_unentered_weakly_exposed`

## Then

Both inserted lines read `weakly_exposed`: the guard is false for every element the loop binds, so no observed call can notice the arm (#11739).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:2996628a -> weakly_exposed
probe:src_lib.py:python_preview:43fc959d -> weakly_exposed
```

## Must Not

Credit the header of an inserted `if` arm as `exposed` when every strong related call provably skips the arm.
