# Fixture: python_returned_dict_local_sibling_key (false-exposed guard: a local that feeds one returned key, asserted at another)

Spec: RIPR-SPEC-0028

## Given

`build` binds two locals and returns them under two literal keys. The diff
changes only the expression bound to `items` (`value * 2` -> `value * 3`):

```python
def build(values):
    items = [value * 3 for value in values]
    errors = [value for value in values if value < 0]
    return {"items": items, "errors": errors}
```

The only related test calls the owner and compares the **other** key:

```python
def test_build():
    assert build([1, 2])["errors"] == []
```

`items` is named nowhere else in the body, so the edit can change the result
only at `"items"`. The test passes on both the old and the new source.

## When

`ripr check` analyzes the diff against the Python preview adapter.

## Then

ripr does **not** classify the change `exposed`. The changed local is read as
the returned display with the local replaced by its old and new expression, so
the dict-element rule of `python_adversarial_dict_field_sibling_key` applies:
credit needs an oracle on the changed key or on the whole result. A collection
compare of one unchanged key's value (`["errors"] == []`) is not a comparison
of the whole result (#18851).

```expected-classes
probe:src_report.py:python_preview:c97fff76 -> weakly_exposed
```

## Must Not

- Credit `exposed` when the only strong oracle subscripts a key the changed
  local does not feed.
- Lose `exposed` for an oracle on the fed key
  (`python_returned_dict_local_changed_key_control`).
- Run any Python runtime; static preview evidence only.
