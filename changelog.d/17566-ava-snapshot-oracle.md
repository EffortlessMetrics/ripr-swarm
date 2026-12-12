<!-- section: Fixed -->
- TypeScript preview: an AVA `t.snapshot(value)` now reads as a snapshot
  check. Before, ripr did not recognize it, reported the test's strongest
  check as `unknown` and advised adding a Jest `toBe`. It now reports
  snapshot evidence and says the stored snapshot is not read. The finding
  still reads as partly noticed, because ripr does not read AVA's binary
  `.snap` file (#17566).
