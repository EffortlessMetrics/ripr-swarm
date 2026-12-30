<!-- section: Fixed -->
- The `doctor_git_timeout_probe` integration test no longer flakes when Git
  trusts racily-clean index timestamps and skips opening a FIFO
  `.gitattributes` (#22208).