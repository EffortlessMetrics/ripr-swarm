# Fixture: self_comparison_float_nan_stays_weak

Spec: RIPR-SPEC-0094

## Given

`add` pushes into a `Vec<f64>`. The change rewrites `v.push(x)` to
`v.push(x / x)`. The test calls `add(&mut b.0, 0.0)` and asserts
`assert_eq!(b.0, b.0.clone())`.

At runtime this assertion does discriminate the change: the old code pushes
`0.0` and the comparison holds, while the new code pushes `0.0 / 0.0`, which is
NaN, and `[NaN] == [NaN]` is false, so the test fails.

## When

```bash
ripr check --root fixtures/self_comparison_float_nan_stays_weak/input \
           --diff fixtures/self_comparison_float_nan_stays_weak/diff.patch --mode fast
```

## Then

The documented contrast for the #13037 self-comparison heuristic (#16227).
`call_deletion` still cannot read a non-reflexive copy comparison without an
owner-side witness, so that finding stays `weakly_exposed` with a `weak`
related row. The `side_effect` probe on the same push admits the copy
comparison only through the non-reflexive `f64` push authority: it promotes to
`exposed` with a `strong` related row. Ordinary derived-equality controls
remain capped elsewhere.

The findings' expected classes (read against `expected/check.json` by
`check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.rs:call_deletion:ad2dbd4c -> weakly_exposed
probe:src_lib.rs:side_effect:962e7ca0 -> exposed
```

## Must Not

- Promote the `call_deletion` finding from the copy comparison.
- Claim the assertion cannot fail.
- Claim runtime mutation adequacy.
