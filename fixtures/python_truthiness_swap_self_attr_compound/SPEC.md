# Fixture: python_truthiness_swap_self_attr_compound

Spec: RIPR-SPEC-0028

## Given

`Addr.__init__` stores the port once. `Addr.authority` changes the first
operand in `self.port and self.port != 80` to `self.port is not None`.
The exact assertions cover the default port (`None`) and port `8080`.
Both versions of the method pass those assertions.

## When

Run `cargo xtask fixtures python_truthiness_swap_self_attr_compound`.

## Then

The finding for `Addr.authority` names `self.port == 0` as the missing
input. Port zero is falsy and distinct from both `None` and `80`.
The original method returns `example.com` and the changed one returns
`example.com:0`.

```expected-classes
probe:src_addr.py:python_preview:d29b9441 -> weakly_exposed
```

## Must Not

Give the exact assertions full credit while every observed input selects
the same branch before and after the edit (#11890).
