<!-- section: Fixed -->
- Editor: the copied verify command now has a before snapshot to read. A new "Before adding the test: copy before-snapshot command" action, also listed on hover, copies the `ripr pilot` run that writes `target/ripr/pilot/repo-exposure.json`; before, no offered command wrote it and the after-snapshot, verify and receipt commands failed from a clean checkout (#21097).
