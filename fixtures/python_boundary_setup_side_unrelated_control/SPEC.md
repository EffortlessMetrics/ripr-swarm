# Fixture: python_boundary_setup_side_unrelated_control

Spec: RIPR-SPEC-0028

## Given

`setup_hook(retries=3)` changes `retries < 0` to `retries <= 0`. Its only
related test calls `setup_hook(2) == 2`. The test class has a `setUp` hook
and module-level code, but neither names the owner. pytest passes both tests
before and after the edit (#18246 control).

## When

`cargo xtask fixtures python_boundary_setup_side_unrelated_control`

## Then

The single finding is `weakly_exposed` and keeps `retries == 0` as its
missing discriminator and repair card: setup code that never names the owner
is not an unread boundary input.

```expected-classes
probe:src_retries.py:python_preview:f0c9e5e1 -> weakly_exposed
```

## Must Not

Withhold the boundary repair target only because the test file has a setup
hook or module-level code.
