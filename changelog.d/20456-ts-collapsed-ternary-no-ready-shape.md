<!-- section: Fixed -->
- TypeScript: a change that collapses a conditional (`proto ? proto + input
  : input` to `input`) no longer offers a ready repair shaped like an
  existing test call. Such a call may take another branch or never select
  the removed arm, so a test written to that shape passes on both versions.
  The repair is now withheld, and the Missing check names the input to add
  (#20456).
