<!-- section: Fixed -->
- A Python `pytest.raises(E, match="...")` or `assertRaisesRegex` assertion
  no longer confirms a changed guard when its literal pattern matches none of
  the messages the function raises and the call under it passes another
  call's result as an argument (`Config(retries=int("x"))`): the argument is
  evaluated first and can raise the expected error itself, so the finding
  reads `weakly_exposed` instead of `exposed` (#18850).
