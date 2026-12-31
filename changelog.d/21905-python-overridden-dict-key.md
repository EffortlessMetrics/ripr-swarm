<!-- section: Fixed -->
- Python no longer reads a whole-dict comparison as `exposed` when the test
  writes its own value under the changed key, or drops that key, before it
  compares (`r["size"] = 6`, `r.pop("size")`, `{**info(2), "size": 6}`,
  `dict(info(2), size=6)`, a comprehension that leaves the key out) (#21905).
