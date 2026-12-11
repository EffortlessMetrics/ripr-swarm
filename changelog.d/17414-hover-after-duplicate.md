<!-- section: Fixed -->
- Editor hover: the "Missing check details" lines no longer print an `after`
  line that repeats the changed expression when there is no `before` to
  compare it with (seen on TypeScript and Python findings), and the change
  lines drop source indentation such as a leading tab (#17414).
