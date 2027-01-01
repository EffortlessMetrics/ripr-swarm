# Fixture: python_message_edit_beside_instance_dict_write_control

Spec: RIPR-SPEC-0238

## Given

The same module and edit as `python_message_edit_beside_instance_dict_write`:
`cached` changes its first error text from `cache must not be None` to `cache
must not be None here`, beside a `__setstate__` that writes an instance
`__dict__`. Here the check of that raise is `match="None$"`, which only the
old text satisfies.

## When

`cargo xtask fixtures python_message_edit_beside_instance_dict_write_control`

## Then

The one finding is `exposed`: the pattern tells the two texts apart, and the
test fails after the edit (#21137).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_caching.py:python_preview:v1-a458c0db -> exposed
```

## Must Not

Report `weakly_exposed`. The instance `__dict__` reading withholds credit only
from a pattern that fits both texts.
