<!-- section: Fixed -->
- `ripr check` no longer prints a test stub command or a "Write this test by
  hand" step after a finding whose gap it withheld ("ripr does not claim a
  gap"). The limitation's own next step is the only advice, so the output no
  longer tells you to write a test the analysis does not ask for (#17360).
