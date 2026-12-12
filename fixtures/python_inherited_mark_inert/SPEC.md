# Fixture: python_inherited_mark_inert

Spec: RIPR-SPEC-0238

Rule 24 governs the inherited mark. RIPR-SPEC-0108 covers the paired
evidence-promotion check (#17963).

## Given

A base class declares `pytestmark = pytest.mark.skipif(False, reason="offline")`.
The subclass test asserts `price(2) == 6`.

## When

The return value in `src/lib.py` changes from `n * 3` to `n * 4`.

## Then

The finding is `exposed`. The literal false condition leaves the assertion
active, so pytest fails on the edit.

```expected-classes
probe:src_lib.py:python_preview:b54b5c85 -> exposed
```

## Must Not

Withhold credit for a mark that can never skip this test.
