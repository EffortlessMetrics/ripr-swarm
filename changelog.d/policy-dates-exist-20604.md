<!-- section: Fixed -->
- A policy date that names a day its month does not have, such as `expires = "2027-02-30"`, is now refused with the reason (`is not a calendar date: February 2027 has 28 days`). It used to load as valid in `.ripr/suppressions.toml`, the gate exception policy and the acknowledgement ledger, so a mistyped date read as active or as already expired (#20604).
