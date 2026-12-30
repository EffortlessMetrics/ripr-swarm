# Fixture: python_unittest_membership_member_return

Spec: RIPR-SPEC-0028

The honesty corpus records this case under RIPR-SPEC-0108.

## Given

A unittest imports the key builder through the qualified module path `pkg.keys.typedkey`. This fixture reduces the typed-cache lookup from #17435.

## When

The key builder changes from tagging every argument with its type to tagging only arguments after the first. Run `python -m unittest tests.test_keys.KeyTests.test_typed_cache` in each revision.

## Then

The integer and float compare equal as dictionary keys when the first argument loses its type tag. The retained test passes before the edit and fails after it at `assertNotIn`. Treat the qualified call in member position as an existing check that may catch the edit. Static analysis can keep the weak classification, but must withhold a ready repair card for this test.

```expected-classes
probe:pkg_keys.py:python_preview:28f6ff18 -> weakly_exposed
```

## Must Not

Offer a repair on the existing test or credit exact discrimination from membership alone.
