<!-- section: Fixed -->
- A SARIF run cut by `RIPR_SARIF_RESULTS_BYTES` no longer reports
  `run_status: "complete"` beside `document_complete: false`: a bounded
  `sarif` run reports `incomplete` and a bounded `repo-sarif` run reports
  `limited_results_bound`, while `analysis_complete` keeps the analysis
  verdict (#17458).
