# Fixture: python_message_edit_beside_instance_dict_write

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`cached` changes its first error text from `cache must not be None` to `cache
must not be None here`. The test checks that raise with `match="None"`, which
both texts satisfy, and the function's other raise with `match="callable"`,
which neither text satisfies. Another class of the module, `Box`, has a
`__setstate__` that does `self.__dict__.update(state)`.

## When

`cargo xtask fixtures python_message_edit_beside_instance_dict_write`

## Then

The one finding is `weakly_exposed`: the `__dict__` is an instance's, so the
module still holds the builtin `TypeError`, its text is the raise's argument,
and the `callable` pattern is read as a check of the other raise (#21137, the
cachetools `cached` instance). Before the fix the `__dict__` spelling alone
turned that reading off and the finding read `exposed`.

## Must Not

Report `exposed`. Both tests pass before and after the edit.
