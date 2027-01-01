<!-- section: Fixed -->
- Repo-seam activation reads supported Rust match arms that share a line and
  keeps activation unknown when an earlier arm may take the test input (#15629).
- A statement on the function's signature line that rebinds a match scrutinee
  now leaves arm selection unread instead of crediting the test's argument
  (#15629).
