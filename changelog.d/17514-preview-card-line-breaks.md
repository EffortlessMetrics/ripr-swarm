<!-- section: Security -->
- A file or directory name with a line break now stays on one row in the Python
  preview repair card (`ripr check`, `explain`, `pilot` and the written pilot
  summary), in the TypeScript preview card's changed-behavior row, in the
  TypeScript raw-evidence and limitation rows, in the Python reason for a
  module-level change, and in pilot's lists of Rust files that do not parse or
  were declined. Where a preview verify command would hold such a character,
  `pilot` and the TypeScript card say there is no verified command instead of
  printing it (#17514).
