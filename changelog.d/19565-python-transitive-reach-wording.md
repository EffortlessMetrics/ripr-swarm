<!-- section: Changed -->
- The `python_transitive_reach_unresolved` limit's description now also names a chain of callers ripr does not fully trace, and its next step reads "Call the changed function, or the changed method on an instance of its class, directly in a test and assert on the result", so the caller-walk case (#18927) is described as well as the same-class case (#19565).
