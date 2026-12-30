<!-- section: Fixed -->
- Evidence records no longer offer a related test with no credited oracle (`oracle_strength: none`, for example a test that asserts nothing) as `recommendation.nearest_test_to_imitate`; the field names a later test that has one, or is `null`. Such a test is still listed in `related_tests[]` and named by `canonical_item.related_test` as the place to work (#12824).
