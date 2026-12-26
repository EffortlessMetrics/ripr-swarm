# Fixture: python_local_receiver_other_class_instance_weak

Spec: RIPR-SPEC-0238

Additional contract: #17495; RIPR-SPEC-0108 (honesty corpus).

## Given

The same `Version.bump_pre` edit as
`python_local_receiver_expected_instance_exposed`, but the receiver is a
test-local `Legacy()` whose own `bump_pre` returns `Version(5, "1")`. The
test still builds `expected = Version(5, "1")`. The real test passes on the
edit, because `Version.bump_pre` never runs.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `weakly_exposed`: a construction of the owner class bound
to another local (`expected`) is not a receiver the owner method is called on.

```expected-classes
probe:src_ver.py:python_preview:29cea518 -> weakly_exposed
```

## Must Not

- Credit the bound-receiver branch through `expected = Version(...)` when the
  method is called on a receiver of another class.
- Infer a runtime mutation result from static evidence.
