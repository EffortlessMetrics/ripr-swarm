<!-- section: Fixed -->
- The VS Code extension copies a gap verify or receipt command that saves its
  output with one `>` redirect under the selected workspace's `target/ripr/`.
  It refused every redirect the server wrote. A second redirect, `>>`, `..`,
  another root or a file outside `target/ripr/` is still refused (#4001).
