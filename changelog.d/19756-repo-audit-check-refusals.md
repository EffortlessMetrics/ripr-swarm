<!-- section: Fixed -->
- The full-repo audit no longer grades a seam `strongly_gripped` from a pin that `check` refuses because the test has a bare `#[should_panic]` or `#[ignore]`, or calls a panic-family macro ripr reads as opaque (`std::panic!`). These seams now read the way `check` reads them (#19756).
