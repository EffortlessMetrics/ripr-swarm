# Fixture: rust_expect_text_edit_unread

Spec: RIPR-SPEC-0240

## Given

Issue #21007. The diff changes only the text of `.expect("..")` in `take`. One
test asserts the returned value, and one `#[should_panic]` test names no text:

```rust
assert_eq!(take(&mut vec![1, 5]), 5);
```

Both tests pass with any text.

## When

The exact diff is analyzed.

## Then

The finding reads `weakly_exposed`. The missing check says that only the text of
a panic changed and that no related test reads it, and the next step says that
no test is needed when the text does not matter.

```expected-classes
probe:src_lib.rs:return_value:cee194af -> weakly_exposed
```

## Must Not

- Read an assertion on the returned value as noticing a changed panic text.
- Use mutation-runtime outcome vocabulary.

Refs #21007.
