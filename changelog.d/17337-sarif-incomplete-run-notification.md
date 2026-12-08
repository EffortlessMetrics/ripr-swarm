<!-- section: Fixed -->
- SARIF: an incomplete diff-scoped run (partial scope, unsupported input, or a failed analysis) now carries a warning `toolExecutionNotifications` entry (`analysis_incomplete`) in `runs[0].invocations`, so GitHub code scanning no longer reads its empty result list as a clean scan. `executionSuccessful` is `false` only when the analysis failed (#17337).
