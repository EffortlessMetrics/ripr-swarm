# Fixture: python_attribute_unpack_keeps_helper_reach

Spec: RIPR-SPEC-0028

Additional contract: #17645 (haversine `_explode_args` shape).

## Given

`src/geo/__init__.py` defines an unrelated `_explode(f)` that returns
`lambda ops: f(**ops.__dict__)`, a private `_check_lat(lat)` that raises for
latitudes outside `[-90, 90]`, and `distance(lat1, lat2)`, which calls
`_check_lat` on both arguments. The tests call `distance` with `-90`, `90`
and `91`. The diff changes `lat > 90` to `lat >= 90`; the real
`test_boundary_ok[90]` fails on the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding is `weakly_exposed` through the `helper_owner_call` relation
from `distance`, as it is without `_explode`: unpacking `**ops.__dict__`
copies an object's attributes and binds no module name, so it does not make
the module's bindings unreadable.

```expected-classes
probe:src_geo___init__.py:python_preview:efc58d90 -> weakly_exposed
```

## Must Not

- Read `no_static_path` or ask for a test that references `_check_lat(`
  when a test reaches it through `distance`.
- Infer a runtime mutation result from static evidence.
