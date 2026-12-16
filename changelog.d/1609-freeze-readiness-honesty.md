<!-- section: Internal / CI -->

- `cargo xtask freeze-readiness` reports `limited`, not `pass`, when a predicate whose description promises a terminal row reads a `final_candidate_execution_only` row: owed execution is debt, not terminality (#1609, #3807, #3922, #4508). Hosted check-run capture now reads every `gh api --paginate` page, including concatenated page objects beyond 100 runs, and still refuses malformed input (#1609).
