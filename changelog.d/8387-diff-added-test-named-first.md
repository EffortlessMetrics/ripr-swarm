<!-- section: Fixed -->
- `ripr check` names a test the diff adds or changes first when no related
  test is confirmed to call the changed code. On serde_json `d8bbd39` the
  reach line and the related-test list named three same-file doctests and
  left out `test_partialeq_f32_out_of_range`, the test the commit added for
  the change, because only a name token linked it. Reach and confidence are
  unchanged (#8387).
