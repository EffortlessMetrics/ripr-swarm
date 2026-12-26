<!-- section: Fixed -->
- `ripr pr-evidence --canonical-delta` no longer prints two `repo seam cache
  entry ignored` warnings about its own temporary snapshot directories, and no
  longer writes a cache into them that is deleted when the run ends. A cache
  that a revision commits under `target/ripr/cache` is still refused and
  reported. `ripr agent status` holds the same guard, so it no longer leaves
  empty cache directories behind either (#21567).
