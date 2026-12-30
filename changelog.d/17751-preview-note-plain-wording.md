<!-- section: Changed -->
- Human `ripr check` output for Python and TypeScript no longer measures
  preview results against a Rust baseline: the preview note now says an empty
  result "is not an all-clear" and to "treat its findings as advisory". JSON
  and SARIF wire strings are unchanged (#17751).
