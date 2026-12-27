<!-- section: Fixed -->
- A weak Python finding no longer says a test "does not observe the changed
  owner's output" when the test's own assertion is only unconfirmed. It now names that test and asks
  you to break the line and run it before writing a new one (#22151).
