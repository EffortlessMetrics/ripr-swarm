# Fixture: python_loop_element_guard_unentered_weakly_exposed

Spec: RIPR-SPEC-0260

## Given

`expand` appends a marker for each empty word (`for arg in args: if not arg: out.append(..)`) and the marker changes from `"-"` to `"*"`. The only test asserts `expand(["a", "b"]) == ["a", "b"]`. No word is empty, so the marked line never runs and the test passes on the old and the new code.

## When

`cargo xtask fixtures python_loop_element_guard_unentered_weakly_exposed`

## Then

The finding reads `weakly_exposed`: the guard is false for every element the loop binds from the literal argument, so no observed input reaches the changed line (#11739).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:fae6eb9b -> weakly_exposed
```

## Must Not

Credit an edit under a guard on a loop element as `exposed` when the guard is provably false for every element every strong related call passes.
