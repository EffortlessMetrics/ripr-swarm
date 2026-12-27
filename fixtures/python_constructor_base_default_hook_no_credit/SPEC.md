# Fixture: python_constructor_base_default_hook_no_credit

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

`Config(Base).__init__` changes its guard from `self.retries < 0` to
`self.retries <= 0`. `Base.describe` is never called, but its default
`allocator=(__new__ := staticmethod(allocate))` runs while the class body
runs and installs `__new__` on `Base`. `Config` inherits it, and for
`retries=0` it returns a stand-in object without running `__init__`. The
unchanged tests build `Config(retries=-1)` under `pytest.raises`,
`Config(retries=2)` and `Config(retries=0)`; pytest passes on both
versions.

## When

`cargo xtask fixtures python_constructor_base_default_hook_no_credit`

## Then

The one finding is `weakly_exposed`: a base method whose signature runs
code when the class body runs keeps the constructor rows abstaining, so the
build is an unread input (#19895 review). Credit for `Config(retries=0)`
would be wrong, because that build never reaches the changed guard.

```expected-classes
probe:src_config.py:python_preview:b80471fc -> weakly_exposed
```

## Must Not

- Credit the on-boundary build as `exposed` when an inherited `__new__`
  installed by a method default can skip `__init__`.
