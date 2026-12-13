<!-- section: Fixed -->
- `ripr check` no longer re-parses the same Cargo manifest text over and over
  while placing files in their Cargo targets. On a workspace with a very
  large root manifest, such as bevy's, that re-parsing took about a quarter
  of the run's CPU time (#17444).
