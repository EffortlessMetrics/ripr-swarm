# Fixture: python_loop_fallthrough_unentered_weakly_exposed

Spec: RIPR-SPEC-0260

## Given

`find` searches `xs` with `for i, x in enumerate(xs): if x == t: return i` and its fall-through changes `return -1` to `return -2`. The only test asserts `find([1, 2], 2) == 1`. The loop returns for that input, so the fall-through never runs and the test passes on the old and the new code.

## When

`cargo xtask fixtures python_loop_fallthrough_unentered_weakly_exposed`

## Then

The finding reads `weakly_exposed` and names `t not in xs` as the missing input: every strong related call returns from inside the loop, so no observed input reaches the fall-through return (#17965).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:a3f911a2 -> weakly_exposed
```

## Must Not

Credit an edit to a search loop's fall-through return as `exposed` from a strong assertion when every observed input provably returns from inside the loop.
