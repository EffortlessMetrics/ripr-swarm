<!-- section: Fixed -->
- TypeScript/JavaScript preview: a CRLF checkout now reads like the same LF
  files. Several downgrade checks refused `\r` text, so a guard no test enters
  read `exposed` instead of `reachable_unrevealed`. A CommonJS module that
  declares an unrelated function beside its class and single export write no
  longer turns a test that requires an unexported class name into `exposed`
  (#18071).
