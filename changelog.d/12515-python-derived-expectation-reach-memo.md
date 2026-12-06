<!-- section: Changed -->
- The Python derived-expectation pass memoizes, per workspace owner, the owners
  it reaches through forwarders instead of rebuilding that set for every
  compared pair, cutting the pass from about a quarter of a pandas warm check's
  CPU time to under a twentieth, with byte-identical output (#12515).
