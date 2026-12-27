# Fixture: python_field_default_other_field_weakly_exposed

Spec: RIPR-SPEC-0238

## Given

Issue #20389. The default of `Item.tag` changes from `"none"` to `"nil"`.
The related test builds `Item` and reads another field, with a literal that
happens to equal the old default:

```python
assert Item(name="none").name == "none"
```

## When

```bash
cargo xtask fixtures python_field_default_other_field_weakly_exposed
```

## Then

The assertion reads `name`, which the test passed, so pytest passes on both
versions. Every related assertion reads another field, and the finding
reads `weakly_exposed` with a next step that builds `Item` without `tag`.

```expected-classes
probe:models.py:python_preview:721739f5 -> weakly_exposed
```

## Must Not

- Credit a field default edit through a read of another field.
- Use mutation-runtime outcome vocabulary.
