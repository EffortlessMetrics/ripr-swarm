# Fixture: python_staticmethod_type_of_argument_alias_control

Spec: RIPR-SPEC-0201

## Given

The same `Version` class, diff and test as
`python_staticmethod_type_self_alias_names_limitation`, but `bump_prerelease`
binds `other = type(token)`: the class of an argument, not of the receiver.

## When

`cargo xtask fixtures python_staticmethod_type_of_argument_alias_control`

## Then

The finding is a plain `no_static_path` with no static limit: only a local
bound to the receiver's own class (`type(self)` or `self.__class__`) is a
same-class route.

```expected-classes
probe:src_version.py:python_preview:993826eb -> no_static_path
```

## Must Not

Name the same-class limitation for a class alias of some other value.
