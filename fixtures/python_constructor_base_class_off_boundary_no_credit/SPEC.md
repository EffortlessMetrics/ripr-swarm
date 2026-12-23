# Fixture: python_constructor_base_class_off_boundary_no_credit

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

`Config(Base).__init__` changes its guard from `self.retries < 0` to
`self.retries <= 0`. `Base` defines a dunder method (`__repr__`), and the
constructor rows read only a base of plain, non-dunder methods, so they
cannot vouch that building `Config` passes its arguments unchanged to
`__init__`. The unchanged tests build `Config(retries=-1)` under
`pytest.raises` and `Config(retries=2)`; neither passes the boundary input
`0`, and pytest passes on both versions.

## When

`cargo xtask fixtures python_constructor_base_class_off_boundary_no_credit`

## Then

The one finding is `weakly_exposed`: the tests build the class, but static
evidence cannot read the inputs those builds pass, so no call is
established to reach the changed boundary (#19864). Before, the abstaining
rows kept the oracle verdict and the finding read `exposed`.

```expected-classes
probe:src_config.py:python_preview:b80471fc -> weakly_exposed
```

## Must Not

- Credit the off-boundary tests as `exposed` because the constructor rows
  abstain.
