<!-- section: Fixed -->
- Outside a Git work tree, `ripr doctor` on a root that holds only source ripr does not analyze (for example a Go module) no longer suggests `ripr pilot` in the Git check's fix: pilot reads the same source and has nothing to analyze there. Roots with Rust or preview-language source keep the pilot route (#17269).
