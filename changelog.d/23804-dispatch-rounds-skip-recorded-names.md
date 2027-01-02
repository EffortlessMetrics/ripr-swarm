<!-- section: Changed -->
- Evidence for a large Rust workspace no longer lists every function a
  trait method can reach once per method. On a workspace of 166,000 seams
  that step examined 28 million function references to record 740 and took
  3 to 5 seconds on one thread; it now examines 31,000 and takes under half
  a second, with the same result (#23804).
