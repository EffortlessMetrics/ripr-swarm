<!-- section: Fixed -->
- The editor hover's TypeScript repair instructions now name the workspace
  root in the verify command: `--root .` is bound to it, and a nested package's
  command changes to that package's full path. A recorded command that cannot
  be bound to the workspace is not shown (#4001).
