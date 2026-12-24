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

The finding reads `weakly_exposed`: the test calls `bump_prerelease` on an
instance of the owner's class, `bump_prerelease` reaches
`_increment_prerelease` through the `cls = type(self)` alias (#17472), and
RIPR-SPEC-0201 slice 2 relates that test to the owner as a reach-only
`helper_owner_call` row through `bump_prerelease`. The row carries no
oracle credit: the assertion is listed as unconfirmed, the observation and
assertion stages stay weak, and no strong discriminator is claimed.

```expected-classes
probe:src_version.py:python_preview:993826eb -> weakly_exposed
```

## Must Not

Promote the finding to `exposed`, grade the `== "rc.1"` assertion as
observing the changed `".2"` value through the helper chain, or tell the
user that no Python test references the changed method. A local bound to
the class of another value stays no edge (see
`python_staticmethod_type_of_argument_alias_control`).
