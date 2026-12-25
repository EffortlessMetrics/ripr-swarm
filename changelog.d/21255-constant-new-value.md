<!-- section: Fixed -->
- Rust: a changed constant now reads `exposed` when an exact test of a function that uses it passes with the new value and fails with the old one. Before, only an outdated test that still expected the old value counted, so writing the right test never cleared the finding. A function reached through a re-export or a module path is not read this way yet (#21255).
