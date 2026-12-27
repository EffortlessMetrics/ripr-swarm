# Fixture: python_method_result_local_exposed

Spec: RIPR-SPEC-0238

## Given

`Queue.expire(now, ttl=3)` returns `[]` when `now < ttl`. The diff changes the
predicate to `now <= ttl`. The unittest builds the receiver through a
subscripted generic alias (`queue = Queue[int]()`), binds the owner's result
twice (`items = queue.expire(2)`, then `items = queue.expire(3)`) and asserts
`self.assertEqual([1, 2], list(items))`. The assertion spells neither the
method nor a changed token; real `pytest` fails after the edit.

## When

`cargo xtask fixtures python_method_result_local_exposed`

## Then

The finding is `exposed` with `alignment_reason`
`strong_oracle_observes_owner_method_result`: every binding of `items` is a
call of the owner on a receiver bound to the owner's class, and the equality
compares that result (#17883).

```expected-classes
probe:src_queue.py:python_preview:96bd2eb1 -> exposed
```

## Must Not

Read the result local as a different sink because the assertion does not
spell `expire`, or credit it through a parameter-name coincidence (#17434).
