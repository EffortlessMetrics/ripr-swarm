<!-- section: Security -->
- `ripr check` no longer runs a `perl-ripr-facts` (or `perllsp`) program
  committed inside the analyzed root. When `ripr.toml` configured a managed
  Perl producer, the exporter was looked up on `PATH` after ripr moved into
  the root, so an empty or `.` `PATH` entry (for example a trailing `:`)
  found the root's copy. ripr now resolves the exporter itself from its own
  working directory, skips empty and `.` entries, refuses a hit whose real
  location is inside the analyzed root unless
  `RIPR_ALLOW_REPO_PERL_EXECUTABLE=1` is set, and runs the file it checked.
  `ripr doctor` already applied this rule (#17514).
