<!-- section: Changed -->
- The LSP marker for a failed analysis attempt, and the withdrawal marker after a failure, now carry their own diagnostic code, `ripr-diagnostic-analysis-failed`, instead of `ripr-diagnostic-analysis-pending`, so a client that filters or styles by code can tell "not analyzed yet" from "analysis failed" (#17006).
