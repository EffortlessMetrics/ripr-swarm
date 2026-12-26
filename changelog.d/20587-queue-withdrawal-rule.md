<!-- section: Internal / CI -->
- Merge flow: `docs/MERGE_FLOW.md` and the `finish-pr` skills say when to withdraw a queued PR. A withdrawal rebuilds every group behind the entry, so a PR whose group is already building is withdrawn only when it is certain to fail or break `main`; other findings are repaired in a follow-up PR, and a PR removed for a runner failure is enqueued again (#20587).
