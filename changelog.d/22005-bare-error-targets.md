<!-- section: Fixed -->
- For a bare TypeScript throw or rejection check, ripr now skips a proposed
  class that also matches the old error when it sees the same class or a
  local base class. It offers a message that tells the errors apart when it
  can prove the difference (#22005).
