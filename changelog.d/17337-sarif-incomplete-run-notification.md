<!-- section: Fixed -->
- SARIF: an incomplete diff-scoped run (partial scope, unsupported input, or a failed analysis) now carries a warning `toolExecutionNotifications` entry (`analysis_incomplete`) in `runs[0].invocations`, so the run discloses its outcome in a standard SARIF field even when `results` is empty. `executionSuccessful` is `false` only when the analysis failed (#17337).
