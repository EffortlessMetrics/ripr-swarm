<!-- section: Fixed -->
- Rust: a returned atomic operation edited only in its memory ordering
  (`x.compare_exchange(0, v, Ordering::AcqRel, ..).is_ok()` to
  `Ordering::Release`) no longer reads `exposed` from a test that asserts the
  returned value. No single-threaded assertion can see an ordering change, so
  the edit now reads `static_unknown`, as the statement form already did. A
  returned or stored `Ordering` value keeps its value reading (#9080).
