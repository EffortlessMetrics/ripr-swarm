<!-- section: Changed -->
- Generated test names now end in `_boundary_test`, `_return_value_test`,
  `_field_test` and `_match_arm_test` instead of `_boundary_discriminator`,
  `_return_value_discriminator`, `_field_discriminator` and
  `_match_arm_discriminator`, in `ripr agent stub` output and in the
  `suggested_test_name`, `recommended_name` and `recommended_test.name` JSON
  values. A test already written under an old ending is not recognised as the
  same test, so ripr suggests the new name beside it (#11020).
