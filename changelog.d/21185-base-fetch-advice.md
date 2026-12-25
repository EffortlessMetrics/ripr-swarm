<!-- section: Fixed -->
- When a `--base` cannot be read, the printed `git` commands now work in three more clones: a full clone of one branch is told to widen the clone before it fetches, a shallow clone with a commit id gets both fetches it needs, and a partial clone of a `file://` remote is no longer told that the remote is unreachable (#21185).
