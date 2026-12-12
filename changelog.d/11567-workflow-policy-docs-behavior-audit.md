<!-- section: Docs -->
- Workflow, policy, badge and interop docs now match the binary: no
  `--fail-on-nonzero` badge flag, `baseline update` also takes
  `--migrate-legacy-identities`, a missing named `policy readiness` input is a
  `config_error`, `gate evaluate` needs `--pr-guidance` or `--gap-ledger`, the
  finding id is `findings[].id`, and the first-PR redirects create their
  directories first (#11567).
