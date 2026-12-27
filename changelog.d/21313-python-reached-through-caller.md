<!-- section: Changed -->
- Python: when tests reach a changed function only by calling one of its
  callers, the finding now names the callers and says RIPR cannot tell whether a
  test would notice (`static_unknown`, `python_transitive_reach_unresolved`).
  It no longer claims a gap (#21313).
