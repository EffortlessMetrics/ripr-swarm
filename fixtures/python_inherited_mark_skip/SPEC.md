# Fixture: python_inherited_mark_skip

Spec: RIPR-SPEC-0238

Rule 24 governs the inherited mark. RIPR-SPEC-0108 covers the paired
evidence-promotion check (#17963).

## Given

A base class declares `pytestmark = pytest.mark.skip(reason="offline")`.
The subclass test asserts `price(2) == 6`.

## When

The return value in `src/lib.py` changes from `n * 3` to `n * 4`.

## Then

The finding is `weakly_exposed` and names the inherited `pytest.mark.skip` in
`related_test_never_runs`. Pytest skips the test on both revisions.

```expected-classes
probe:src_lib.py:python_preview:b54b5c85 -> weakly_exposed
```

## Must Not

Give credit for the skipped assertion.
