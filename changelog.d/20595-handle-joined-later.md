<!-- section: Fixed -->
- Rust: an assertion inside `let h = tokio::spawn(async { .. });` or
  `let h = std::thread::spawn(|| ..);` now counts when a later `h.await.unwrap()`
  or `h.join().unwrap()` brings its panic back to the test. The finding read
  `reachable_unrevealed` although the test fails on the change. A handle that is
  dropped, or joined with `.ok()` or `let _ =`, still gives no credit (#20595).
