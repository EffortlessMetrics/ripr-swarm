<!-- section: Fixed -->
- `ripr first-pr` records the paths of its inputs relative to the root when they lie inside it. The command it prints as the next step passes absolute paths, and VS Code refused the packet that command wrote as "outside the workspace" (#22585).
- VS Code: a first-pr packet that waits for a missing or unusable artifact reads as blocked and says what to regenerate. It read "contains an unsafe command", because the recovery steps ripr writes into it chain two commands or run `ripr check` (#22585).
