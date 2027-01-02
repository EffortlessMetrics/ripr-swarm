<!-- section: Changed -->
- The repo-exposure format defines a second scope, `"scope": "seam_file"` with
  `scope_file`, for a snapshot that holds the seams of one production file.
  No command writes it yet; this change teaches every reader what it means.
  `ripr agent verify` and `ripr outcome` compare two seam-file snapshots of
  the same file and refuse a pair whose scopes differ. The verify result, the
  receipt, `ripr continue`, `ripr status` and `ripr agent review-summary`
  state that such a comparison covered only that file's seams and that seams
  in other files were not compared. `ripr calibrate cargo-mutants`,
  `ripr reports gap-ledger --repo-exposure` and the PR evidence delta refuse
  a seam-file snapshot instead of reading one file as the repository.
  Whole-repository documents are unchanged (#23777).
