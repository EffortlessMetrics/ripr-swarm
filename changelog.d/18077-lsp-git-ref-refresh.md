<!-- section: Fixed -->
- The editor server now refreshes after a commit on the current branch, a checkout in a linked worktree, or a fetch that moves the comparison base. It used to keep showing findings for a diff that no longer existed until another save, because it watched only the root `.git/HEAD` (#18077).
