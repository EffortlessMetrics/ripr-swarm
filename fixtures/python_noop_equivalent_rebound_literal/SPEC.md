# Fixture: python_noop_equivalent_rebound_literal (no-op guard: an equivalent literal change over a constant-bound name)

Spec: RIPR-SPEC-0028

## Given

`scale` rebinds its parameter to `0` before the changed return, and the diff
changes `return x * 2` to `return x * 3`:

```python
def scale(x):
    x = 0
    return x * 3
```

The only test asserts `scale(4) == 0`, a strong exact-value oracle that reaches
the changed line. Both versions return `0` on every call.

## When

`cargo xtask fixtures python_noop_equivalent_rebound_literal`

## Then

ripr emits no behavior probe for the change: the finding set is empty and
nothing is classified `exposed`. Every name the changed expression reads is
bound to a constant by the straight-line statements before it, and both
versions evaluate to the same value of the same type there, so the edit has no
behavior delta for a test to notice (#17255). A constant both versions compute
differently (`x = 1`), a binding a call may skip (`if ...: x = 0`) or one that
is not a constant (`x = int(0)`) keeps its probe (unit controls in
`constant_arithmetic_tests.rs`).

## Must Not

- Classify the change `exposed`: no test can notice a change that alters no
  result.
- Downgrade it to `weakly_exposed` with a missing input: no input separates
  the two versions, so that repair cannot be carried out.
- Run any Python runtime; static preview evidence only.
