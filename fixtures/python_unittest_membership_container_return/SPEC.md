# Fixture: python_unittest_membership_container_return

Spec: RIPR-SPEC-0028

The honesty corpus records this case under RIPR-SPEC-0108.

## Given

A unittest imports the key builder through the qualified module path `pkg.keys.typedkey`. This fixture reduces the typed-cache lookup from #17435.

## When

The key builder changes from tagging every argument with its type to tagging only arguments after the first. Run `python -m unittest tests.test_keys.KeyTests.test_typed_cache` in each revision.

## Then

The literal `"cached"` appears in the container independently of the computed key. The retained test passes before and after the edit. A call that occurs only in the container does not check membership of the changed return, so the member-position rule must leave the existing weak-test route available.

```expected-classes
probe:pkg_keys.py:python_preview:28f6ff18 -> weakly_exposed
```

## Must Not

Withhold repair solely because the owner call appears in the assertion’s container.
