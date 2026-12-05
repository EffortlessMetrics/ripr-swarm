<!-- section: Fixed -->
- A mistyped `--base` in a shallow single-branch clone is reported as "No ref named `X`" with a did-you-mean against local, remote-tracking and tag names, and the widening advice is conditional on the ref living on origin and bound to the selected root with `git -C` (#16955).
