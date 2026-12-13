# Fixture: python_staticmethod_type_self_alias_names_limitation

Spec: RIPR-SPEC-0201

## Given

`Version.bump_prerelease` binds `cls = type(self)` and calls the static method
`cls._increment_prerelease(...)` (the python-semver `bump_prerelease` shape
from #17472). The diff changes the `".1"` suffix returned by
`_increment_prerelease`. The only test calls `Version().bump_prerelease()`
and asserts on the result, so it runs the changed static method through the
class alias.

## When

`cargo xtask fixtures python_staticmethod_type_self_alias_names_limitation`

## Then

The finding stays `no_static_path` with no related tests, and it names
`static_limit_kind = python_transitive_reach_unresolved` through the
same-class route: the test related to `bump_prerelease` may reach
`_increment_prerelease` through the `cls = type(self)` alias.

```expected-classes
probe:src_version.py:python_preview:993826eb -> no_static_path
```

## Must Not

Promote the finding, list the caller's test as a related test, or tell the
user that no Python test references the changed method.
