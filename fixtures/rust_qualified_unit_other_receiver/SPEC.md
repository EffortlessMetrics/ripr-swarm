# Fixture: rust_qualified_unit_other_receiver

Spec: RIPR-SPEC-0108
Related spec: RIPR-SPEC-0197
Issue: #20766

## Given

The integration test calls `T::read(1)` and discards the answer. Its only
assertion checks `h::FLAG.read(1)`. Here `FLAG` is a unit struct whose
method always adds three. The test passes on both sides of the change
from `a > 0` to `a > 1` in `T::read`.

## When

```bash
cargo xtask fixtures rust_qualified_unit_other_receiver
```

## Then

The discarded call gives `z_owner` a direct link to `T::read`. The
assertion on `FLAG` gives that owner no observation.

```expected-classes
probe:src_target.rs:predicate:e5c80c6a -> reachable_unrevealed
```

## Must Not

- Use a matching method name to credit a check of the other type.
