# Fixture: display_field_unprinted_control

Spec: RIPR-SPEC-0225

## Given

Production code changes a field initializer of the struct literal `Version::new`
returns (`minor,` to `minor: patch,`). The type's `Display` impl writes
`self.major` and `self.patch` only. The related test compares
`format!("{}", Version::new(1, 2, 3))` with an exact string.

## When

```bash
ripr check --root fixtures/display_field_unprinted_control/input \
           --diff fixtures/display_field_unprinted_control/diff.patch --mode fast
```

## Then

The exact rendering never reads `minor`, so it cannot notice the edit and the
finding stays `weakly_exposed`. This is the should-stay-`weakly_exposed`
control for decision 13 (an exact `Display` rendering pins only a field the
type's `Display` impl prints).

```expected-classes
probe:src_lib.rs:field_construction:441819a3 -> weakly_exposed
probe:src_lib.rs:static_unknown:6e9c01aa -> static_unknown
```

## Must Not

- Promote the `minor` field finding to `exposed` through a rendering that
  does not print the field.
- Use mutation-runtime outcome vocabulary.
