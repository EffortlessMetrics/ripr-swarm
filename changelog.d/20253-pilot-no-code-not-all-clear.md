<!-- section: Fixed -->
- `ripr pilot` no longer says "No gap was found" or that it checked Rust code when it analyzed none (for example a stray `.rs` file with no `Cargo.toml`, only tests or examples, or only generated source): it says why, `pilot-summary.json` records `analysis_status: "incomplete"`, and `ripr agent status` gives the same reason (#20253).
