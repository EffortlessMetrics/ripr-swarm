<!-- section: Fixed -->
- Gate: an exception policy whose `status` is not `active` or `final` (for example `"Final"`, or a typo) is now a `config_error` that names the value. Before, it loaded as a ledger without final enforcement, so `status = "Final"` let active exceptions through with no warning (#21197).
