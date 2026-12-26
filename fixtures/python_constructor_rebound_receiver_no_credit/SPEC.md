# Fixture: python_constructor_rebound_receiver_no_credit

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

`Config.__init__` changes its guard from `self.retries < 0` to
`self.retries <= 0`. After storing `self.retries = retries`, the constructor
runs `from src import defaults as self`, so the guard reads
`defaults.retries` (5), not the value the call passed. The unchanged tests
build `Config(retries=-1)` under `pytest.raises`, and `Config(retries=2)` and
`Config(retries=0)`, reading `.retries` back. The guard never sees the
passed value, so each test gives the same result on both versions:
`test_negative` fails on both (nothing raises), and the other two pass on
both.

## When

`cargo xtask fixtures python_constructor_rebound_receiver_no_credit`

## Then

The one finding is `weakly_exposed`: a constructor that rebinds its
receiver keeps the constructor rows abstaining, so `Config(retries=0)` is
not read as the input at the boundary (#20167).

```expected-classes
probe:src_config.py:python_preview:b80471fc -> weakly_exposed
```

## Must Not

- Credit the on-boundary build as `exposed` when the guard's `self` is no
  longer the instance the call built.
