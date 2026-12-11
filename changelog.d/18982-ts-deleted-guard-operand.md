<!-- section: Fixed -->
- TypeScript: deleting one operand of a multi-line condition, such as
  `|| Array.isArray(value)`, is read as a change to the condition, not as a
  deleted side-effect call. Such a deletion no longer reads as `exposed`
  ("appear noticed by tests") from a value assertion that never passes the
  removed case (#18982).
