# Fixture: python_field_default_read_control

Spec: RIPR-SPEC-0238

## Given

Issue #20389, the control. The default of `Item.tag` changes from `"none"`
to `"nil"`. The related test builds `Item` without `tag` and reads it:

```python
assert Item(name="ab").tag == "none"
```

## When

```bash
cargo xtask fixtures python_field_default_read_control
```

## Then

The assertion reads the default, so pytest fails on the new version and the
finding keeps `exposed`.

```expected-classes
probe:models.py:python_preview:721739f5 -> exposed
```

## Must Not

- Withhold credit from an assertion that reads the changed default.
- Use mutation-runtime outcome vocabulary.
