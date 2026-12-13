# Fixture: vec_index_first_element_zero_input_control

Spec: RIPR-SPEC-0197

## Given

Issue #18860 (case 1). `weight` changes from `input * 2` to `input * 3`, and
the related test pins `vec![weight(0)][0] == 0`. A one-element `vec!` indexed
at zero is the call's own value, and `weight(0)` is 0 under both versions, so
the test passes before and after the change.

## When

The exact diff is analyzed.

## Then

The projection reads as the bare call `assert_eq!(weight(0), 0)` does: the
asserted input does not separate the two versions, so the finding stays
`weakly_exposed`.

```expected-classes
probe:src_lib.rs:return_value:6ea804bb -> weakly_exposed
```

## Must Not

- Credit a one-element `vec!` projection of a call whose old and new value
  agree at its literal arguments.
- Use mutation-runtime outcome vocabulary.
