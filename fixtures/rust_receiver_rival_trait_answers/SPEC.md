# Fixture: rust_receiver_rival_trait_answers

Spec: RIPR-SPEC-0158

## Given

`Level::over(&self)` changes from `self.0 > 10` to `self.0 >= 10`. `Level` also
implements `Gauge` of another crate, which is not part of the input:

```rust
pub trait Gauge: Sized {
    fn over(self) -> bool {
        true
    }
}
```

The only test imports `Gauge` and asserts `Level(10).over()`.

## When

`ripr check` analyzes the changed comparison.

## Then

Method lookup prefers `Gauge::over(self)` to the inherent `&self` method, so the
test passes before and after the change and never runs the owner. ripr cannot
read the other crate, so it does not credit the receiver on the boundary, and
the finding stays below `exposed` (#20375).

```expected-classes
probe:src_lib.rs:predicate:50ce7c26 -> weakly_exposed
probe:src_lib.rs:return_value:2d275f66 -> weakly_exposed
```

## Must Not

Report `exposed` because the test's receiver holds the boundary value.
