<!-- section: Fixed -->
- A Rust package whose `[lib] name` differs from its package name no longer counts the package name as one of its own crate names. An integration test's `use <package-name>::Type;` names whichever dependency is keyed that way, so ripr no longer relates that test to the package's code. (#20017)
