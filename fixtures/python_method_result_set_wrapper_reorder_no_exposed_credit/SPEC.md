# Fixture: python_method_result_set_wrapper_reorder_no_exposed_credit

Spec: RIPR-SPEC-0238

## Given

`Cache.expire(limit)` returns the keys below `limit` in sorted order. The diff
reverses that order (`sorted(self.entries, reverse=True)`). The unittest
binds `items = cache.expire(3)` on a receiver built as `Cache()` and asserts
`self.assertEqual({1, 2}, set(items))`. `set` erases order, so real `pytest`
passes before and after the edit.

## When

`cargo xtask fixtures python_method_result_set_wrapper_reorder_no_exposed_credit`

## Then

The finding stays `weakly_exposed`: `set`, `frozenset` and `sorted` erase
order or repeats, so a comparison under them is not an exact observation of
the owner's result (#18849).

```expected-classes
probe:src_cache.py:python_preview:cdde6b51 -> weakly_exposed
```

## Must Not

Read an equality under an order- or multiplicity-erasing wrapper as an exact
pin of the owner's result.
