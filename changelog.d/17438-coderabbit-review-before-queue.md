<!-- section: Internal / CI -->
- `.coderabbit.yaml` has CodeRabbit review Draft pull requests and start no
  automatic review once a PR carries `merge-ready`, and `docs/MERGE_FLOW.md`
  adds a pre-enqueue readback: wait for the bot reviewers' check runs on the
  head, then read the review threads once more (#17438).
