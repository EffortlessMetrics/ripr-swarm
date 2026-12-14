# Fixture: rust_overflow_pin_wrapped

Spec: RIPR-SPEC-0197

## Given

`sum(a: u8, b: u8)` changes from `a * b` to `a + b`, and the only test pins
`sum(250, 10) == 4`, the new version's wrapped sum. The old version wraps to
196.

## When

`ripr check` analyzes the changed tail.

## Then

Under `--release` the pin tells the versions apart (4 against 196), so the
finding keeps its `exposed` reading (#19611). The refusal withholds credit
only; it does not remove this one.

```expected-classes
probe:src_lib.rs:return_value:96589bb2 -> exposed
```

## Must Not

Refuse the pin of a value one version returns in a release build.
