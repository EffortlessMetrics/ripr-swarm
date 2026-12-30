<!-- section: Added -->
- Library: `project_production_ripr_analysis_receipt` and
  `ProductionRiprAnalysisResult` map production analysis facts into
  `RiprAnalysisReceiptV1`, refusing stale or unsupported input and never
  reading a weak or unknown class as completed. The exports are listed as
  unstable and no CLI command uses them yet (#11532, #19854).
