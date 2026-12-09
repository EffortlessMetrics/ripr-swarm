<!-- section: Security -->
- `ripr check` no longer runs a `perl-ripr-facts` (or `perllsp`) program
  committed inside the analyzed repository. When `ripr.toml` configured a
  managed Perl producer, the exporter was looked up on `PATH` after ripr moved
  into the repository, so a relative or empty `PATH` entry (such as `.` or a
  trailing `:`) found the repository's copy. ripr now resolves the exporter
  itself, skips those entries, refuses a hit inside the repository unless
  `RIPR_ALLOW_REPO_PERL_EXECUTABLE=1` is set, and runs the file it checked.
  `ripr doctor` already applied this rule (#17514).
