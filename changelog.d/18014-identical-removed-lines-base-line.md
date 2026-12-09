<!-- section: Changed -->
- Rust removed-code findings whose removed lines share identical text in one run now each report their own old-file `base_line` by hunk position, when the probe order determines the pairing; otherwise `base_line` stays absent (#18014).
