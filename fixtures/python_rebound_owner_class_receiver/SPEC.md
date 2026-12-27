# Fixture: python_rebound_owner_class_receiver

Spec: RIPR-SPEC-0238

## Given

`Stats.record` adds to `self.writes`; the diff changes the increment from 1 to
2. The only test imports `Stats` and then rebinds the name at module level
(`Stats = Other`), so `Stats()` builds the test's own `Other`, which never runs
the owner. `assert stats.writes == 0` passes under both versions (pytest
confirms the mutant survives).

## When

```bash
ripr check --root fixtures/python_rebound_owner_class_receiver/input --diff fixtures/python_rebound_owner_class_receiver/diff.patch
```

## Then

The changed behavior is `weakly_exposed`: the receiver is not bound to the
owner class, so the direct assertion is not credited.

## Must Not

Read the receiver as an instance of the owner class when the test module
rebinds the class name, or credit it `exposed`. The same test without the
rebinding stays `exposed`.
