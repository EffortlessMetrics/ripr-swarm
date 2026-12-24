# Fixture: python_related_test_changed_parameter_keyword

Spec: RIPR-SPEC-0238

## Given

A Python function changes `age > max_age` to `age >= max_age`. Two pytest
tests call it with equally strong exact assertions. `test_plain` in
`tests/test_a_plain.py` never passes `max_age`; `test_limit` in
`tests/test_b_limit.py` passes `max_age=10` by keyword but at `age` 5, so
neither places `age == max_age`.

## When

```bash
cargo xtask fixtures python_related_test_changed_parameter_keyword
```

or:

```bash
ripr check \
  --root fixtures/python_related_test_changed_parameter_keyword/input \
  --diff fixtures/python_related_test_changed_parameter_keyword/diff.patch \
  --mode fast
```

## Then

- The finding stays `weakly_exposed`: no related input sits at the boundary.
- The first related-test row, the `Related test` headline and the suggested
  test are `test_limit`, the test that passes the parameter the changed
  predicate reads, although `tests/test_a_plain.py` sorts first (#15292).

## Must Not

- Change the class because of row order.
- Let a weaker test lead a stronger one because it passes the keyword.
- Execute pytest.
