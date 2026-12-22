<!-- section: Fixed -->
- TypeScript now relates a static method to calls made through its class’s
  default import, including under a different local name. A separate named
  export with the same spelling no longer gets credit for that method. A call
  spread into an array or argument list no longer reaches the import when the
  test body declares its own binding of that name, and neither does a static
  method call when the test body destructures one (#18991).
