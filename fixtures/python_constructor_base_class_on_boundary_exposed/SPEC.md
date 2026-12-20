# Fixture: python_constructor_base_class_on_boundary_exposed

Spec: RIPR-SPEC-0028

## Given

`Config(Base).__init__` changes its guard from `self.retries < 0` to
`self.retries <= 0`. `Base` defines only a plain helper method that nothing
in the module calls, so building `Config` still passes its arguments
unchanged to `__init__`. The unchanged tests build `Config(retries=-1)`
under `pytest.raises`, `Config(retries=2)` and `Config(retries=0)`. The last
one passes the boundary input `0`: it passes on the old version and fails
on the new one.

## When

`cargo xtask fixtures python_constructor_base_class_on_boundary_exposed`

## Then

The one finding is `exposed`: the constructor rows read the calls through
the plain base, and one of them sits on the changed boundary (#19864).
Before, any base other than `object` or an empty class made the rows
abstain, and the finding read `weakly_exposed`.

```expected-classes
probe:src_config.py:python_preview:b80471fc -> exposed
```

## Must Not

- Withhold credit from the on-boundary test because `Config` has a base
  class of plain methods.
