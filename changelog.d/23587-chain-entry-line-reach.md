<!-- section: Fixed -->
- `ripr check` no longer credits a pin on a wrapper's result to a changed
  helper line unless the pinned call is shown to run that line, for example a
  test whose argument returns at a guard above the change no longer reads
  `exposed`. Some tests that do run the line in a shape `ripr` does not read
  also lose the credit. A line that runs but whose value is discarded is still
  credited; see the known limits in RIPR-SPEC-0159 (#23587).
