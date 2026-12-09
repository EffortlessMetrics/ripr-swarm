<!-- section: Fixed -->
- A TypeScript, JavaScript, Python or Rust adapter run that fails no longer tells you to
  fix "the failing Perl facts exporter". An adapter that stopped on an
  internal error says so and asks you to re-run and report it; other
  failures point at the failure in the detail. Only a failed Perl producer
  keeps the exporter advice (#17960).
