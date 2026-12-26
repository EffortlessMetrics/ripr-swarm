# Fixture: nested_owner_call_absorbing_input_control

Spec: RIPR-SPEC-0197

## Given

Issue #19069. `weight` changes from `input * 2` to `input * 3`. The related test asserts `weight(weight(0)) == 0`: the inner call is 0 under both versions and so is the outer, so the test passes before and after the change.

## When

The exact diff is analyzed.

## Then

The finding reads as the bare `assert_eq!(weight(0), 0)` does, `weakly_exposed`.

```expected-classes
probe:src_lib.rs:return_value:6ea804bb -> weakly_exposed
```

## Must Not

- Credit an owner call whose old and new value agree at its literal arguments because of a second call whose value no assertion reads, or a nested call of the same fold.
- Use mutation-runtime outcome vocabulary.
