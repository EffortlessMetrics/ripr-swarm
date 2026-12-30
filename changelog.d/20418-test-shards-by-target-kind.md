<!-- section: Internal / CI -->
- The two hosted test jobs divide the workspace by kind of test target instead
  of by hash: one runs the unit tests and the xtask integration tests, the
  other the remaining integration tests, and each compiles only what it runs. The verifier now proves the cover by
  comparing the programs both jobs built with the workspace's test targets
  (#20418).
