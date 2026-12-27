<!-- section: Fixed -->
- `ripr gate evaluate --gap-ledger` now refuses a ledger whose `status` is
  `blocked` with a `config_error` (exit 2). It used to read it as zero gaps,
  so an enforcing gate passed without evaluating any. A `no_records` ledger is
  still admitted (#19575, #19600).
