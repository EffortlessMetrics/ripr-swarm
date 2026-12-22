# Fixture: python_dataclass_rebound_field_on_boundary_exposed

Spec: RIPR-SPEC-0028

## Given

A `@dataclass` `Config.__post_init__` changes its guard from
`self.retries < 0` to `self.retries <= 0`. The class body rebinds the
field to another literal after its methods (`retries = 5`), so the field's
default is not the `3` its annotation shows, but the field stays an
`__init__` parameter in the same place. The unchanged tests build
`Config(retries=-1)` under `pytest.raises`, `Config(retries=2)` and
`Config(retries=0)`. The last one passes the boundary input `0`: it passes
on the old version and fails on the new one.

## When

`cargo xtask fixtures python_dataclass_rebound_field_on_boundary_exposed`

## Then

The one finding is `exposed`: every test passes the field explicitly, so
the unsure default is never read, and the constructor rows place one call
on the changed boundary (#19864 option 2). Before, any second binding of
the field made the rows abstain, and the finding read `weakly_exposed`.

```expected-classes
probe:src_config.py:python_preview:4dce8c66 -> exposed
```

## Must Not

- Withhold credit from the on-boundary test because the class body rebinds
  the field's default to a literal.
