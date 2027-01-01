# Fixture: python_staticmethod_type_of_argument_alias_control

Spec: RIPR-SPEC-0201

## Given

The same `Version` class, diff and test as
`python_staticmethod_type_self_alias_names_limitation`, but `bump_prerelease`
binds `other = type(token)`: the class of an argument, not of the receiver.

## When

`cargo xtask fixtures python_staticmethod_type_of_argument_alias_control`

## Then

The finding does not name the same-class limitation: only a local bound to
the receiver's own class (`type(self)` or `self.__class__`) is a same-class
route. Since #21884 it is `static_unknown` with the weaker caller-reach limit
instead of a plain `no_static_path`: the test makes a `Version`, and
`bump_prerelease` calls a method named `_increment_prerelease` on some object,
so ripr says it cannot tell whether that object is an instance of `Version`.
It relates no test.

```expected-classes
probe:src_version.py:python_preview:993826eb -> static_unknown
```

## Must Not

Name the same-class limitation for a class alias of some other value.
