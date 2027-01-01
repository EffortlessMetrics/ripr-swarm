# Fixture: python_returned_dict_local_changed_key_control (control: a local that feeds one returned key, asserted at that key)

Spec: RIPR-SPEC-0028

## Given

The same owner and diff as `python_returned_dict_local_sibling_key`: `build`
returns `{"items": items, "errors": errors}` and the diff changes only the
expression bound to `items` (`value * 2` -> `value * 3`).

The related test compares the key the changed local feeds:

```python
def test_build():
    assert build([1, 2])["items"] == [2, 4]
```

The test passes on the old source and fails on the new one.

## When

`ripr check` analyzes the diff against the Python preview adapter.

## Then

The change stays `exposed`: the oracle subscripts the changed key (#18851).

```expected-classes
probe:src_report.py:python_preview:c97fff76 -> exposed
```

## Must Not

- Drop the credit of an exact assertion on the key the changed local feeds.
- Run any Python runtime; static preview evidence only.
