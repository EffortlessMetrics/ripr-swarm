# Fixture: python_method_result_alternate_constructor_exposed

Spec: RIPR-SPEC-0238

## Given

`Version.bump_pre(token)` takes its `"1"` arm when `token == ""`. The diff
changes the predicate to `token != ""`. The test asserts
`str(Version.parse("5").bump_pre("")) == "5-1"`; `parse` is a plain
`@classmethod` whose every `return` is `cls(...)`. Real `pytest` fails after
the edit.

## When

`cargo xtask fixtures python_method_result_alternate_constructor_exposed`

## Then

The finding is `exposed` with `alignment_reason`
`strong_oracle_observes_owner_method_result`: the receiver is an instance of
the owner's class because the class's own alternate constructor built it
(#17883).

```expected-classes
probe:src_ver.py:python_preview:89036195 -> exposed
```

## Must Not

Leave the receiver unbound because it is not spelled `Version(...)`.
