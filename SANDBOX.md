# ripr PR-workflow sandbox (not a real branch of ripr)

Isolated base branch used by the "Make PR comments and annotations useful" thread to
exercise ripr 0.11.0's CI surfaces on real pull requests: the generated
`ripr init --ci github` workflow, the `ripr-check` action, SARIF upload,
PR comments and badges. The crate is a copy of bytesize (MIT/Apache-2.0).
Nothing here merges into main; the branch and its PRs are deleted afterwards.
