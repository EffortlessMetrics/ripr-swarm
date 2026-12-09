<!-- section: Fixed -->
- `ripr check` builds the whole-workspace index once for its stub-route
  pass instead of once per lookup: the selected row's entry facts and each
  file's stub choices now share one preparation of the same corpus. On cold
  polkadot-sdk checks with two such lookups the run dropped from about 65 s
  to 41 s and from 48 s to 37 s, with identical output (#18222).
