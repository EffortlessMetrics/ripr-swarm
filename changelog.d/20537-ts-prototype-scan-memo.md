<!-- section: Changed -->
- `ripr check` no longer re-reads a whole TypeScript or JavaScript file to
  ask whether a name is rebound or declared at every call it visits while
  looking for prototype writes. A bundled file with thousands of
  `Object.create(` calls was read once per call; each name is now answered
  once per scan. A warm `check` of a 12-file change in
  backstage went from about 8.3 s to 4.3 s with identical output (#20537).
